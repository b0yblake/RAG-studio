//! REST endpoints for accounts, sessions, projects and memberships (L02).
//!
//! Every request re-reads the session and the permissions from the store;
//! nothing is cached. A store error denies the request (fail closed).
//! State-changing requests need an allowed `Origin` and, once signed in,
//! the session's CSRF token. Secrets never appear in responses other than
//! the login reply, nor in logs or the audit.

use axum::Router;
use axum::extract::{DefaultBodyLimit, FromRequest, FromRequestParts, Path, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, patch, post, put};
use rag_auth::accounts::{self, NewUser, Status, UserView};
use rag_auth::audit::{self, Event, Outcome};
use rag_auth::projects::{self, MemberView, ProjectView};
use rag_auth::sessions::{self, ActiveSession, NewSession};
use rag_auth::{AuthError, Principal, Role, password};
use rag_core::api::{self, error_code};
use rag_documents::DocError;
use rag_store::StoreError;
use rag_store::rusqlite::{self, Connection, Transaction};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::server::{AppState, Ctx, RequestId, api_error};
use crate::site::Site;

pub(crate) fn api_routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route(api::LOGIN_PATH, post(login))
        .route(api::LOGOUT_PATH, post(logout))
        .route(api::ME_PATH, get(me))
        .route(api::ME_PASSWORD_PATH, post(change_password))
        .route(api::USERS_PATH, get(list_users).post(create_user))
        .route(api::USER_PATH, patch(patch_user))
        .route(
            api::USER_IDENTITY_PATH,
            get(crate::mcp_routes::get_identity).put(crate::mcp_routes::set_identity),
        )
        .route(
            api::MCP_CLIENTS_PATH,
            get(crate::mcp_routes::list_clients).post(crate::mcp_routes::allow_client),
        )
        .route(api::PROJECTS_PATH, get(list_projects).post(create_project))
        .route(api::PROJECT_PATH, get(get_project).patch(rename_project))
        .route(api::MEMBERS_PATH, get(list_members).post(add_member))
        .route(api::MEMBER_PATH, put(set_member_role).delete(remove_member))
        .route(api::SEARCH_PATH, post(crate::search_routes::search))
        .route(api::STATUS_PATH, get(crate::search_routes::status))
        .route(api::CHUNK_PATH, get(crate::search_routes::get_chunk))
        .route(
            api::INDEX_RUNS_PATH,
            get(crate::index_routes::list_runs).post(crate::index_routes::sync),
        )
        .route(api::INDEX_RUN_PATH, get(crate::index_routes::get_run))
        .route(
            api::MEASUREMENTS_PATH,
            get(crate::measure_routes::measurements),
        )
        .route(api::ADMIN_MODELS_PATH, get(crate::models::list_models))
        .route(
            api::ADMIN_MODEL_PUBLISH_PATH,
            post(crate::models::publish_model),
        )
        .route(
            api::ADMIN_MODEL_RETIRE_PATH,
            post(crate::models::retire_model),
        )
        .route(
            api::ADMIN_RERANKER_PUBLISH_PATH,
            post(crate::rerankers::publish_reranker),
        )
        .route(
            api::ADMIN_RERANKER_RETIRE_PATH,
            post(crate::rerankers::retire_reranker),
        )
        .merge(pairing_routes())
        .merge(document_routes())
        .route_layer(middleware::from_fn_with_state(state, origin_guard))
        .merge(device_routes())
}

/// What a signed-in person does about devices and cloud channels (L05).
fn pairing_routes() -> Router<AppState> {
    use crate::device_routes as dev;
    Router::new()
        .route(api::PAIRINGS_PATH, post(dev::issue_pairing))
        .route(api::PAIRING_PATH, get(dev::get_pairing))
        .route(api::PAIRING_CONFIRM_PATH, post(dev::confirm_pairing))
        .route(api::PAIRING_CANCEL_PATH, post(dev::cancel_pairing))
        .route(api::BINDINGS_PATH, get(dev::list_bindings))
        .route(api::BINDING_REVOKE_PATH, post(dev::revoke_binding))
        .route(
            api::PROJECT_CHANNELS_PATH,
            get(dev::get_project_channels).put(dev::set_project_channels),
        )
        .route(api::DOCUMENT_CHANNELS_PATH, put(dev::set_document_channels))
}

/// What a device calls without a session: outside the origin guard (it is
/// not a browser), refusing session cookies, limited per address (L05).
fn device_routes() -> Router<AppState> {
    use crate::device_routes as dev;
    Router::new()
        .route(api::PAIRING_CLAIM_PATH, post(dev::claim))
        .route(api::PAIRING_REDEEM_PATH, post(dev::redeem))
        .route(api::DEVICE_TOKEN_PATH, post(dev::refresh_token))
        .route(api::DEVICE_REVOKE_PATH, post(dev::revoke_self))
        .merge(upload_routes())
}

/// What the uploader of a folder calls with its own credential (L11).
fn upload_routes() -> Router<AppState> {
    use crate::upload_routes as up;
    Router::new()
        .route(api::SYNC_COMPARE_PATH, post(up::compare))
        .route(api::SYNC_DRAFTS_PATH, post(up::put_draft))
        .layer(DefaultBodyLimit::max(
            crate::docs_routes::DOCUMENT_BODY_BYTES,
        ))
}

/// Document routes accept larger bodies than the 64 KiB default.
fn document_routes() -> Router<AppState> {
    use crate::docs_routes as docs;
    use crate::knowledge_routes as know;
    Router::new()
        .route(
            api::DOCUMENTS_PATH,
            get(docs::list_documents).post(docs::create_document),
        )
        .route(api::DOCUMENT_PATH, get(docs::get_document))
        .route(api::DOCUMENT_SOURCE_PATH, get(docs::get_source))
        .route(
            api::DOCUMENT_REVISION_SOURCE_PATH,
            get(docs::get_revision_source),
        )
        .route(api::DOCUMENT_REVISIONS_PATH, get(know::list_revisions))
        .route(
            api::DOCUMENT_PROFILE_PATH,
            get(know::get_profile).put(know::propose_profile),
        )
        .route(
            api::DOCUMENT_PROFILE_DECISION_PATH,
            post(know::decide_profile),
        )
        .route(api::DOCUMENT_DRAFTS_PATH, post(docs::create_draft))
        .route(api::DRAFT_PATH, get(docs::get_draft).put(docs::save_draft))
        .route(api::DOCUMENT_PUBLISH_PATH, post(docs::publish))
        .route(api::JOB_PATH, get(docs::get_job))
        .route(api::JOB_CANCEL_PATH, post(docs::cancel_job))
        .route(api::DOCUMENT_WITHDRAW_PATH, post(docs::withdraw))
        .layer(DefaultBodyLimit::max(docs::DOCUMENT_BODY_BYTES))
}

// ------------------------------------------------------------ failures ----

pub(crate) enum Fail {
    Auth(AuthError),
    Doc(DocError),
    /// The store did not answer. Logged; the client sees `unavailable`.
    Store(String),
    /// The disk is full: nothing of the request was saved.
    Full,
    /// The store is not open (starting, failed or stopping).
    NotReady,
    /// What was asked cannot run now (e.g. `hybrid_unavailable`): 503 with
    /// that code.
    Unavailable(&'static str),
    /// Too many searches wait already: 503, try again in a second.
    Busy,
    /// The search was stopped at its time limit: 504. Not a 503, which
    /// clients send again by themselves.
    TookTooLong,
}

impl From<AuthError> for Fail {
    fn from(error: AuthError) -> Self {
        Self::Auth(error)
    }
}

impl From<rag_search::SearchError> for Fail {
    fn from(error: rag_search::SearchError) -> Self {
        use rag_search::SearchError;
        match error {
            SearchError::Auth(auth) => Self::Auth(auth),
            SearchError::Invalid(code) => Self::Auth(AuthError::Invalid(code)),
            SearchError::StaleSnapshot { .. } => Self::Auth(AuthError::Conflict("stale_snapshot")),
            SearchError::Unavailable(code) => Self::Unavailable(code),
        }
    }
}

impl From<DocError> for Fail {
    fn from(error: DocError) -> Self {
        match error {
            DocError::Auth(auth) => Self::Auth(auth),
            other => Self::Doc(other),
        }
    }
}

impl Fail {
    /// The code of the reply, for counting (L13-T01).
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::Auth(error) => match error {
                AuthError::Unauthenticated => error_code::UNAUTHENTICATED,
                AuthError::NotFound => error_code::NOT_FOUND,
                AuthError::InvalidCredentials => error_code::INVALID_CREDENTIALS,
                AuthError::RateLimited { .. } => error_code::RATE_LIMITED,
                AuthError::Internal(_) => error_code::INTERNAL,
                AuthError::Forbidden(code)
                | AuthError::Invalid(code)
                | AuthError::Conflict(code)
                | AuthError::CredentialRejected(code) => code,
            },
            Self::Doc(_) => "document",
            Self::Store(_) | Self::NotReady => error_code::UNAVAILABLE,
            Self::Full => error_code::STORAGE_FULL,
            Self::Unavailable(code) => code,
            Self::Busy => error_code::SEARCH_BUSY,
            Self::TookTooLong => error_code::SEARCH_TIMEOUT,
        }
    }

    pub(crate) fn respond(self, ctx: &Ctx) -> Response {
        match self {
            Self::Doc(error) => doc_error(ctx, error),
            Self::Auth(AuthError::Unauthenticated) => ctx.error(
                StatusCode::UNAUTHORIZED,
                error_code::UNAUTHENTICATED,
                "sign in first",
            ),
            Self::Auth(AuthError::NotFound) => {
                ctx.error(StatusCode::NOT_FOUND, error_code::NOT_FOUND, "not found")
            }
            Self::Auth(AuthError::Forbidden(code)) => {
                ctx.error(StatusCode::FORBIDDEN, code, "not allowed")
            }
            Self::Auth(AuthError::Invalid(code)) => {
                ctx.error(StatusCode::BAD_REQUEST, code, "invalid request")
            }
            Self::Auth(AuthError::Conflict(code)) => {
                ctx.error(StatusCode::CONFLICT, code, "conflict")
            }
            Self::Auth(AuthError::InvalidCredentials) => ctx.error(
                StatusCode::UNAUTHORIZED,
                error_code::INVALID_CREDENTIALS,
                "login or password is wrong",
            ),
            Self::Auth(AuthError::RateLimited { retry_after_secs }) => {
                rate_limited(ctx, retry_after_secs)
            }
            Self::Auth(AuthError::CredentialRejected(code)) => {
                let mut response = ctx.error(
                    StatusCode::UNAUTHORIZED,
                    code,
                    "the device credential was refused",
                );
                response.headers_mut().insert(
                    header::WWW_AUTHENTICATE,
                    HeaderValue::from_static("Bearer realm=\"rag-hub\""),
                );
                response
            }
            Self::Auth(AuthError::Internal(reason)) => {
                tracing::error!(request_id = %ctx.request_id, %reason, "internal error");
                ctx.error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    error_code::INTERNAL,
                    "internal error",
                )
            }
            Self::Store(reason) => {
                tracing::warn!(request_id = %ctx.request_id, %reason, "store error; request denied");
                ctx.error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    error_code::UNAVAILABLE,
                    "the Hub cannot answer now",
                )
            }
            Self::Full => {
                tracing::error!(request_id = %ctx.request_id, "the disk is full; nothing was saved");
                ctx.error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    error_code::STORAGE_FULL,
                    "the disk of the Hub is full; nothing was saved",
                )
            }
            Self::NotReady => ctx.error(
                StatusCode::SERVICE_UNAVAILABLE,
                error_code::UNAVAILABLE,
                "the Hub is not ready",
            ),
            Self::Unavailable(code) => ctx.error(
                StatusCode::SERVICE_UNAVAILABLE,
                code,
                "this search mode is not available now; use mode auto",
            ),
            Self::Busy => {
                let mut response = ctx.error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    error_code::SEARCH_BUSY,
                    "too many searches are waiting; nothing was searched",
                );
                response
                    .headers_mut()
                    .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
                response
            }
            Self::TookTooLong => ctx.error(
                StatusCode::GATEWAY_TIMEOUT,
                error_code::SEARCH_TIMEOUT,
                "the search took too long and was stopped",
            ),
        }
    }
}

/// Document outcomes. A 412 names the current ETag so the client can fetch
/// it, compare with what it holds and retry; the client's text is never
/// discarded by the Hub, only not saved.
fn doc_error(ctx: &Ctx, error: DocError) -> Response {
    match error {
        DocError::Auth(auth) => Fail::Auth(auth).respond(ctx),
        DocError::Invalid(code) => ctx.error(StatusCode::BAD_REQUEST, code, "invalid request"),
        DocError::TooLarge => ctx.error(
            StatusCode::PAYLOAD_TOO_LARGE,
            error_code::DOCUMENT_TOO_LARGE,
            "documents are limited to 512 KiB",
        ),
        DocError::UnsupportedMediaType(code) => ctx.error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            code,
            "only Markdown (.md) and plain text (.txt) in UTF-8",
        ),
        DocError::Unsafe(code) => ctx.error(
            StatusCode::UNPROCESSABLE_ENTITY,
            code,
            "the content was refused for safety",
        ),
        DocError::PreconditionRequired => ctx.error(
            StatusCode::PRECONDITION_REQUIRED,
            error_code::PRECONDITION_REQUIRED,
            "send If-Match with the ETag you last read",
        ),
        DocError::PreconditionFailed { current_etag } => {
            let mut response = ctx.error(
                StatusCode::PRECONDITION_FAILED,
                error_code::ETAG_MISMATCH,
                "it changed since you read it: reload, compare and save again",
            );
            if let Ok(value) = HeaderValue::from_str(&format!("\"{current_etag}\"")) {
                response.headers_mut().insert(header::ETAG, value);
            }
            response
        }
        DocError::Conflict(code) => ctx.error(StatusCode::CONFLICT, code, "conflict"),
        DocError::BaseChanged {
            head_revision_id,
            etag,
        } => {
            // Tells the client where to start again: a new draft from this
            // head, with the changes carried over, then publish with `etag`.
            let body = serde_json::json!({
                "error": {
                    "code": error_code::BASE_CHANGED,
                    "message": "someone published first: start a new draft from head_revision_id, carry your changes over and publish again",
                    "head_revision_id": head_revision_id,
                },
                "request_id": ctx.request_id,
            });
            let mut response = (StatusCode::CONFLICT, Json(body)).into_response();
            if let Ok(value) = HeaderValue::from_str(&format!("\"{etag}\"")) {
                response.headers_mut().insert(header::ETAG, value);
            }
            response
        }
    }
}

pub(crate) fn rate_limited(ctx: &Ctx, retry_after_secs: u64) -> Response {
    let mut response = ctx.error(
        StatusCode::TOO_MANY_REQUESTS,
        error_code::RATE_LIMITED,
        "too many attempts",
    );
    if let Ok(value) = HeaderValue::from_str(&retry_after_secs.to_string()) {
        response.headers_mut().insert(header::RETRY_AFTER, value);
    }
    response
}

pub(crate) fn respond(ctx: &Ctx, result: Result<Response, Fail>) -> Response {
    result.unwrap_or_else(|fail| fail.respond(ctx))
}

// --------------------------------------------------------------- store ----

/// The request's time, UTC `YYYY-MM-DDTHH:MM:SSZ`: the system clock, or the
/// fixed test clock of a debug build (rule effective dates, code and token
/// lifetimes).
pub(crate) fn clock(conn: &Connection, fixed: Option<String>) -> rusqlite::Result<String> {
    match fixed {
        Some(now) => Ok(now),
        None => conn.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ', 'now')", [], |row| {
            row.get(0)
        }),
    }
}

fn store_fail(error: impl std::fmt::Display) -> Fail {
    Fail::Store(error.to_string())
}

impl From<StoreError> for Fail {
    fn from(error: StoreError) -> Self {
        if error.is_full() {
            Self::Full
        } else {
            store_fail(error)
        }
    }
}

pub(crate) async fn read<T: Send + 'static>(
    state: &AppState,
    f: impl FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static,
) -> Result<T, Fail> {
    let store = state.store().ok_or(Fail::NotReady)?;
    tokio::task::spawn_blocking(move || store.read(|conn| f(conn).map_err(StoreError::from)))
        .await
        .map_err(store_fail)?
        .map_err(Fail::from)
}

pub(crate) async fn write<T: Send + 'static>(
    state: &AppState,
    f: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<T> + Send + 'static,
) -> Result<T, Fail> {
    let store = state.store().ok_or(Fail::NotReady)?;
    tokio::task::spawn_blocking(move || store.write(move |tx| f(tx).map_err(StoreError::from)))
        .await
        .map_err(store_fail)?
        .map_err(Fail::from)
}

/// Records a denied request. Best effort: the request stays denied even if
/// the audit cannot be written.
pub(crate) async fn record_denial(
    state: &AppState,
    ctx: &Ctx,
    actor: Option<&Principal>,
    action: &'static str,
    project_id: Option<&str>,
    reason: &'static str,
) {
    let actor = actor.cloned();
    let request_id = ctx.request_id.clone();
    let project_id = project_id.map(str::to_owned);
    let written = write(state, move |tx| {
        audit::record(
            tx,
            &Event {
                request_id: Some(&request_id),
                actor: actor.as_ref(),
                action,
                project_id: project_id.as_deref(),
                object_id: None,
                reason: Some(reason),
                device_id: None,
            },
            Outcome::Denied,
        )
    })
    .await;
    if written.is_err() {
        tracing::warn!(request_id = %ctx.request_id, action, "denial could not be audited");
    }
}

pub(crate) fn denial_reason(error: &AuthError) -> &'static str {
    match error {
        AuthError::Unauthenticated => "inactive_account",
        AuthError::NotFound => "not_visible",
        AuthError::Forbidden(code) | AuthError::CredentialRejected(code) => code,
        _ => "denied",
    }
}

// ------------------------------------------------ origin, session, CSRF ----

fn is_safe(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

/// State-changing requests must come from the Hub's own origin. Requests
/// without `Origin` are refused too: browsers always send it on such
/// requests, so a missing header means a non-browser or a downgrade.
///
/// The exception is a device: a request with an `Authorization` header and
/// no session cookie is not a browser riding a session (a page cannot set
/// that header cross-site without CORS, which the Hub never grants). The
/// handler then accepts the device credential only where a device may read
/// ([`crate::device_routes::Reader`]) and refuses it everywhere else.
async fn origin_guard(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if is_safe(request.method()) {
        return next.run(request).await;
    }
    let headers = request.headers();
    if crate::device_routes::bearer(headers).is_some()
        && cookie(headers, state.site().session_cookie()).is_none()
    {
        return next.run(request).await;
    }
    let origin_ok = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|origin| state.site().origin_allowed(origin));
    let cross_site = headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("cross-site"));
    if origin_ok && !cross_site {
        return next.run(request).await;
    }
    let (parts, _body) = request.into_parts();
    let ctx = Ctx::from_parts(&parts);
    record_denial(
        &state,
        &ctx,
        None,
        "request.origin",
        None,
        "origin_rejected",
    )
    .await;
    ctx.error(
        StatusCode::FORBIDDEN,
        error_code::ORIGIN_REJECTED,
        "state-changing requests must come from this Hub's own page",
    )
}

pub(crate) fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.trim().to_owned())
}

/// A valid session of an active account. On state-changing requests the
/// `X-CSRF-Token` header must match the session. A device credential is
/// never a session: alone it answers `session_required`, with a cookie
/// `ambiguous_credentials`.
pub(crate) struct Auth(pub(crate) ActiveSession);

impl FromRequestParts<AppState> for Auth {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        let ctx = Ctx::from_parts(parts);
        let unauthenticated = || {
            ctx.error(
                StatusCode::UNAUTHORIZED,
                error_code::UNAUTHENTICATED,
                "sign in first",
            )
        };
        let session_cookie = cookie(&parts.headers, state.site().session_cookie());
        if let Some(bearer) = crate::device_routes::bearer(&parts.headers) {
            return Err(match session_cookie {
                Some(_) => crate::device_routes::ambiguous(&ctx),
                None => crate::device_routes::refuse_device(state, &ctx, bearer).await,
            });
        }
        let Some(token) = session_cookie else {
            return Err(unauthenticated());
        };
        let session = match read(state, move |conn| sessions::validate(conn, &token)).await {
            Ok(Some(session)) => session,
            Ok(None) => return Err(unauthenticated()),
            Err(fail) => return Err(fail.respond(&ctx)),
        };
        if !is_safe(&parts.method) {
            let presented = parts
                .headers
                .get(api::CSRF_HEADER)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default();
            if !session.csrf_matches(presented) {
                record_denial(
                    state,
                    &ctx,
                    Some(&session.principal),
                    "request.csrf",
                    None,
                    "csrf_rejected",
                )
                .await;
                return Err(ctx.error(
                    StatusCode::FORBIDDEN,
                    error_code::CSRF_REJECTED,
                    "missing or wrong CSRF token",
                ));
            }
        }
        if session.needs_touch {
            let id = session.session_id.clone();
            if write(state, move |tx| sessions::touch(tx, &id))
                .await
                .is_err()
            {
                tracing::warn!(request_id = %ctx.request_id, "session activity not recorded");
            }
        }
        Ok(Self(session))
    }
}

/// JSON body with a generic error: the client's input (which may hold a
/// password) is never echoed back.
pub(crate) struct ApiJson<T>(pub(crate) T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for ApiJson<T> {
    type Rejection = Response;

    async fn from_request(request: Request, state: &S) -> Result<Self, Response> {
        let request_id = request
            .extensions()
            .get::<RequestId>()
            .map(|id| id.0.clone())
            .unwrap_or_default();
        match Json::<T>::from_request(request, state).await {
            Ok(Json(value)) => Ok(Self(value)),
            Err(rejection) if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE => {
                Err(api_error(
                    &request_id,
                    StatusCode::PAYLOAD_TOO_LARGE,
                    error_code::PAYLOAD_TOO_LARGE,
                    "request body is too large",
                ))
            }
            Err(_) => Err(api_error(
                &request_id,
                StatusCode::BAD_REQUEST,
                error_code::INVALID_REQUEST,
                "request body must be JSON with the documented fields",
            )),
        }
    }
}

// --------------------------------------------------------------- bodies ----

#[derive(Debug, Serialize)]
struct UserBody {
    id: String,
    login: String,
    display_name: String,
    hub_operator: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<String>,
}

impl From<&Principal> for UserBody {
    fn from(principal: &Principal) -> Self {
        Self {
            id: principal.user_id.clone(),
            login: principal.login.clone(),
            display_name: principal.display_name.clone(),
            hub_operator: principal.hub_operator,
            status: None,
        }
    }
}

impl From<UserView> for UserBody {
    fn from(user: UserView) -> Self {
        Self {
            id: user.id,
            login: user.login,
            display_name: user.display_name,
            hub_operator: user.hub_operator,
            status: Some(user.status),
        }
    }
}

#[derive(Debug, Serialize)]
struct ProjectBody {
    id: String,
    name: String,
    policy_rev: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<&'static str>,
}

impl ProjectBody {
    fn with_role(project: ProjectView) -> Self {
        Self {
            role: Some(project.role.as_str()),
            id: project.id,
            name: project.name,
            policy_rev: project.policy_rev,
        }
    }
}

#[derive(Debug, Serialize)]
struct MemberBody {
    user_id: String,
    login: String,
    display_name: String,
    role: &'static str,
    status: String,
}

impl From<MemberView> for MemberBody {
    fn from(member: MemberView) -> Self {
        Self {
            role: member.role.as_str(),
            user_id: member.user_id,
            login: member.login,
            display_name: member.display_name,
            status: member.status,
        }
    }
}

fn parse_role(value: &str) -> Result<Role, Fail> {
    Role::parse(value).ok_or(Fail::Auth(AuthError::Invalid("invalid_role")))
}

fn created<T: Serialize>(body: T) -> Response {
    (StatusCode::CREATED, Json(body)).into_response()
}

// ------------------------------------------------------------- sessions ----

fn cookie_header(
    site: &Site,
    name: &str,
    value: &str,
    max_age: i64,
    http_only: bool,
) -> Option<HeaderValue> {
    let mut cookie = format!("{name}={value}; Path=/; Max-Age={max_age}; SameSite=Strict");
    if http_only {
        cookie.push_str("; HttpOnly");
    }
    if site.secure_cookies() {
        cookie.push_str("; Secure");
    }
    HeaderValue::from_str(&cookie).ok()
}

fn set_session_cookies(
    response: &mut Response,
    site: &Site,
    token: &str,
    csrf: &str,
    max_age: i64,
) {
    let headers = response.headers_mut();
    for value in [
        cookie_header(site, site.session_cookie(), token, max_age, true),
        cookie_header(site, site.csrf_cookie(), csrf, max_age, false),
    ]
    .into_iter()
    .flatten()
    {
        headers.append(header::SET_COOKIE, value);
    }
}

#[derive(Deserialize)]
struct LoginBody {
    login: String,
    password: String,
}

#[derive(Serialize)]
struct LoginReply {
    user: UserBody,
    csrf_token: String,
    expires_at: String,
}

async fn login(
    State(state): State<AppState>,
    ctx: Ctx,
    ApiJson(body): ApiJson<LoginBody>,
) -> Response {
    if let Err(retry_after_secs) = state.login_limiter().check(ctx.peer) {
        record_denial(&state, &ctx, None, "auth.login", None, "rate_limited").await;
        return rate_limited(&ctx, retry_after_secs);
    }
    let Some(store) = state.store() else {
        return Fail::NotReady.respond(&ctx);
    };
    let request_id = ctx.request_id.clone();
    let outcome = tokio::task::spawn_blocking(
        move || -> Result<Result<(Principal, NewSession), AuthError>, StoreError> {
            let candidate = store.read(|conn| Ok(accounts::login_lookup(conn, &body.login)?))?;
            // Argon2 runs here, outside the single writer.
            let password_ok = candidate.verify(&body.password);
            store.write(move |tx| {
                Ok(accounts::login_finish(
                    tx,
                    &candidate,
                    password_ok,
                    Some(&request_id),
                )?)
            })
        },
    )
    .await;
    let (principal, session) = match outcome {
        Ok(Ok(Ok(pair))) => pair,
        Ok(Ok(Err(error))) => return Fail::Auth(error).respond(&ctx),
        Ok(Err(error)) => return Fail::from(error).respond(&ctx),
        Err(error) => return store_fail(error).respond(&ctx),
    };
    let mut response = Json(LoginReply {
        user: UserBody::from(&principal),
        csrf_token: session.csrf.plain.clone(),
        expires_at: session.expires_at.clone(),
    })
    .into_response();
    set_session_cookies(
        &mut response,
        state.site(),
        &session.token.plain,
        &session.csrf.plain,
        sessions::ABSOLUTE_HOURS * 3600,
    );
    response
}

async fn logout(State(state): State<AppState>, ctx: Ctx, Auth(session): Auth) -> Response {
    let request_id = ctx.request_id.clone();
    let ended = write(&state, move |tx| {
        sessions::revoke(tx, &session.session_id)?;
        audit::record(
            tx,
            &Event {
                request_id: Some(&request_id),
                actor: Some(&session.principal),
                action: "auth.logout",
                object_id: Some(&session.session_id),
                ..Event::default()
            },
            Outcome::Ok,
        )
    })
    .await;
    match ended {
        Ok(()) => {
            let mut response = StatusCode::NO_CONTENT.into_response();
            set_session_cookies(&mut response, state.site(), "", "", 0);
            response
        }
        Err(fail) => fail.respond(&ctx),
    }
}

#[derive(Serialize)]
struct MeReply {
    user: UserBody,
}

async fn me(Auth(session): Auth) -> Json<MeReply> {
    Json(MeReply {
        user: UserBody::from(&session.principal),
    })
}

#[derive(Deserialize)]
struct PasswordBody {
    current_password: String,
    new_password: String,
}

async fn change_password(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    ApiJson(body): ApiJson<PasswordBody>,
) -> Response {
    if let Err(retry_after_secs) = state.login_limiter().check(ctx.peer) {
        return rate_limited(&ctx, retry_after_secs);
    }
    let Some(store) = state.store() else {
        return Fail::NotReady.respond(&ctx);
    };
    let request_id = ctx.request_id.clone();
    let outcome =
        tokio::task::spawn_blocking(move || -> Result<Result<(), AuthError>, StoreError> {
            let principal = session.principal;
            let Some(seen) =
                store.read(|conn| Ok(accounts::password_hash_of(conn, &principal.user_id)?))?
            else {
                return Ok(Err(AuthError::Unauthenticated));
            };
            let current_ok = password::verify(&body.current_password, &seen);
            let new_phc = if current_ok {
                match accounts::prepare_password(&principal.login, &body.new_password) {
                    Ok(phc) => phc,
                    Err(error) => return Ok(Err(error)),
                }
            } else {
                String::new()
            };
            let session_id = session.session_id;
            store.write(move |tx| {
                Ok(accounts::change_password(
                    tx,
                    &principal,
                    &session_id,
                    &seen,
                    current_ok,
                    &new_phc,
                    Some(&request_id),
                )?)
            })
        })
        .await;
    match outcome {
        Ok(Ok(Ok(()))) => StatusCode::NO_CONTENT.into_response(),
        Ok(Ok(Err(error))) => Fail::Auth(error).respond(&ctx),
        Ok(Err(error)) => Fail::from(error).respond(&ctx),
        Err(error) => store_fail(error).respond(&ctx),
    }
}

// ---------------------------------------------------------------- users ----

#[derive(Serialize)]
struct UsersReply {
    users: Vec<UserBody>,
}

async fn list_users(State(state): State<AppState>, ctx: Ctx, Auth(session): Auth) -> Response {
    let result = async {
        let actor = session.principal.clone();
        match read(&state, move |conn| accounts::list_users(conn, &actor)).await? {
            Ok(users) => Ok(Json(UsersReply {
                users: users.into_iter().map(UserBody::from).collect(),
            })
            .into_response()),
            Err(error) => {
                record_denial(
                    &state,
                    &ctx,
                    Some(&session.principal),
                    "user.list",
                    None,
                    denial_reason(&error),
                )
                .await;
                Err(Fail::Auth(error))
            }
        }
    }
    .await;
    respond(&ctx, result)
}

#[derive(Deserialize)]
struct NewUserBody {
    login: String,
    display_name: String,
    password: String,
    #[serde(default)]
    hub_operator: bool,
}

async fn create_user(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    ApiJson(body): ApiJson<NewUserBody>,
) -> Response {
    let result = async {
        if !session.principal.hub_operator {
            record_denial(
                &state,
                &ctx,
                Some(&session.principal),
                "user.create",
                None,
                "operator_required",
            )
            .await;
            return Err(Fail::Auth(AuthError::Forbidden("operator_required")));
        }
        let login = body.login.clone();
        let phc =
            tokio::task::spawn_blocking(move || accounts::prepare_password(&login, &body.password))
                .await
                .map_err(store_fail)??;
        let actor = session.principal.clone();
        let request_id = ctx.request_id.clone();
        let user = write(&state, move |tx| {
            accounts::create_user(
                tx,
                &actor,
                &NewUser {
                    login: &body.login,
                    display_name: &body.display_name,
                    password_phc: &phc,
                    hub_operator: body.hub_operator,
                },
                Some(&request_id),
            )
        })
        .await??;
        Ok(created(MeReply {
            user: UserBody::from(user),
        }))
    }
    .await;
    respond(&ctx, result)
}

#[derive(Deserialize)]
struct UserPatch {
    status: String,
}

async fn patch_user(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(user_id): Path<String>,
    ApiJson(body): ApiJson<UserPatch>,
) -> Response {
    let result = async {
        let status = match body.status.as_str() {
            "active" => Status::Active,
            "disabled" => Status::Disabled,
            _ => return Err(Fail::Auth(AuthError::Invalid("invalid_status"))),
        };
        let actor = session.principal.clone();
        let request_id = ctx.request_id.clone();
        let user = write(&state, move |tx| {
            accounts::set_status(tx, &actor, &user_id, status, Some(&request_id))
        })
        .await??;
        Ok(Json(MeReply {
            user: UserBody::from(user),
        })
        .into_response())
    }
    .await;
    respond(&ctx, result)
}

// ------------------------------------------------------------- projects ----

#[derive(Serialize)]
struct ProjectsReply {
    projects: Vec<ProjectBody>,
}

#[derive(Serialize)]
struct ProjectReply {
    project: ProjectBody,
}

async fn list_projects(State(state): State<AppState>, ctx: Ctx, Auth(session): Auth) -> Response {
    let result = async {
        let actor = session.principal.clone();
        let projects = read(&state, move |conn| projects::list_projects(conn, &actor)).await?;
        Ok(Json(ProjectsReply {
            projects: projects.into_iter().map(ProjectBody::with_role).collect(),
        })
        .into_response())
    }
    .await;
    respond(&ctx, result)
}

#[derive(Deserialize)]
struct NewProjectBody {
    name: String,
    admin_user_id: String,
}

async fn create_project(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    ApiJson(body): ApiJson<NewProjectBody>,
) -> Response {
    let result = async {
        let actor = session.principal.clone();
        let request_id = ctx.request_id.clone();
        let project = write(&state, move |tx| {
            projects::create_project(
                tx,
                &actor,
                &body.name,
                &body.admin_user_id,
                Some(&request_id),
            )
        })
        .await??;
        // The operator is not a member: no role in the reply.
        Ok(created(ProjectReply {
            project: ProjectBody {
                id: project.id,
                name: project.name,
                policy_rev: project.policy_rev,
                role: None,
            },
        }))
    }
    .await;
    respond(&ctx, result)
}

async fn get_project(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(project_id): Path<String>,
) -> Response {
    let result = async {
        let (actor, id) = (session.principal.clone(), project_id.clone());
        match read(&state, move |conn| projects::get_project(conn, &actor, &id)).await? {
            Ok(project) => Ok(Json(ProjectReply {
                project: ProjectBody::with_role(project),
            })
            .into_response()),
            Err(error) => {
                let reason = denial_reason(&error);
                record_denial(
                    &state,
                    &ctx,
                    Some(&session.principal),
                    "project.view",
                    Some(&project_id),
                    reason,
                )
                .await;
                Err(Fail::Auth(error))
            }
        }
    }
    .await;
    respond(&ctx, result)
}

#[derive(Deserialize)]
struct RenameBody {
    name: String,
}

async fn rename_project(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(project_id): Path<String>,
    ApiJson(body): ApiJson<RenameBody>,
) -> Response {
    let result = async {
        let actor = session.principal.clone();
        let request_id = ctx.request_id.clone();
        let project = write(&state, move |tx| {
            projects::rename_project(tx, &actor, &project_id, &body.name, Some(&request_id))
        })
        .await??;
        Ok(Json(ProjectReply {
            project: ProjectBody::with_role(project),
        })
        .into_response())
    }
    .await;
    respond(&ctx, result)
}

// -------------------------------------------------------------- members ----

#[derive(Serialize)]
struct MembersReply {
    members: Vec<MemberBody>,
}

#[derive(Serialize)]
struct MemberReply {
    member: MemberBody,
}

async fn list_members(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(project_id): Path<String>,
) -> Response {
    let result = async {
        let (actor, id) = (session.principal.clone(), project_id.clone());
        match read(&state, move |conn| {
            projects::list_members(conn, &actor, &id)
        })
        .await?
        {
            Ok(members) => Ok(Json(MembersReply {
                members: members.into_iter().map(MemberBody::from).collect(),
            })
            .into_response()),
            Err(error) => {
                let reason = denial_reason(&error);
                record_denial(
                    &state,
                    &ctx,
                    Some(&session.principal),
                    "member.list",
                    Some(&project_id),
                    reason,
                )
                .await;
                Err(Fail::Auth(error))
            }
        }
    }
    .await;
    respond(&ctx, result)
}

#[derive(Deserialize)]
struct NewMemberBody {
    login: String,
    role: String,
}

async fn add_member(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(project_id): Path<String>,
    ApiJson(body): ApiJson<NewMemberBody>,
) -> Response {
    let result = async {
        let role = parse_role(&body.role)?;
        let actor = session.principal.clone();
        let request_id = ctx.request_id.clone();
        let member = write(&state, move |tx| {
            projects::add_member(
                tx,
                &actor,
                &project_id,
                &body.login,
                role,
                Some(&request_id),
            )
        })
        .await??;
        Ok(created(MemberReply {
            member: MemberBody::from(member),
        }))
    }
    .await;
    respond(&ctx, result)
}

#[derive(Deserialize)]
struct RoleBody {
    role: String,
}

#[derive(Serialize)]
struct RoleReply {
    user_id: String,
    role: &'static str,
}

async fn set_member_role(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path((project_id, user_id)): Path<(String, String)>,
    ApiJson(body): ApiJson<RoleBody>,
) -> Response {
    let result = async {
        let role = parse_role(&body.role)?;
        let actor = session.principal.clone();
        let request_id = ctx.request_id.clone();
        let target = user_id.clone();
        let role = write(&state, move |tx| {
            projects::set_member_role(tx, &actor, &project_id, &target, role, Some(&request_id))
        })
        .await??;
        Ok(Json(RoleReply {
            user_id,
            role: role.as_str(),
        })
        .into_response())
    }
    .await;
    respond(&ctx, result)
}

async fn remove_member(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path((project_id, user_id)): Path<(String, String)>,
) -> Response {
    let result = async {
        let actor = session.principal.clone();
        let request_id = ctx.request_id.clone();
        write(&state, move |tx| {
            projects::remove_member(tx, &actor, &project_id, &user_id, Some(&request_id))
        })
        .await??;
        Ok(StatusCode::NO_CONTENT.into_response())
    }
    .await;
    respond(&ctx, result)
}
