//! Device pairing and read-only AI credentials over REST (L05, ADR 0007).
//!
//! A person signed in on the Web asks for a one-time code
//! (`POST /pairings`), the device claims it (`POST /pairings/claim`), the
//! person confirms the device that claimed it, and the device redeems its
//! claim secret for a short-lived access token and a rotating refresh
//! token. The routes the device calls carry no session and sit outside the
//! origin guard; each is limited per address. Codes, secrets and tokens
//! travel only in JSON bodies, never in URLs, and are never logged.
//!
//! A device credential made for reading reads only `status`, `search` and chunks of the
//! project its binding names, on the binding's channel ([`Reader`]). Every
//! other endpoint wants a person's session and answers `session_required`.

use axum::extract::{FromRequestParts, Path, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use rag_auth::audit::{self, Event, Outcome};
use rag_auth::devices::{
    self, BindingView, Claim, Credentials, DeviceSession, NewPairing, PairingView, Purpose,
    Redeemed,
};
use rag_auth::sessions::{self, ActiveSession};
use rag_auth::{AuthError, Principal};
use rag_core::api::error_code;
use rag_search::Channel;
use rag_store::rusqlite::{self, Connection};
use serde::{Deserialize, Serialize};

use crate::routes::{
    ApiJson, Auth, Fail, clock, cookie, rate_limited, read, record_denial, respond, write,
};
use crate::server::{AppState, Ctx};
use crate::usage::Reading;

/// How long a waiting device should pause before asking again.
const REDEEM_POLL_SECS: u64 = 2;

// --------------------------------------------------------- credentials ----

/// The `Authorization` header, if any: the Bearer value, or an empty string
/// when the header holds anything else (refused like a wrong token).
pub(crate) fn bearer(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?;
    let text = value.to_str().unwrap_or_default().trim();
    let token = match text.split_once(' ') {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("bearer") => rest.trim(),
        _ => "",
    };
    Some(token.to_owned())
}

/// Audits a request a device made, on behalf of the binding's owner.
pub(crate) async fn record_device(
    state: &AppState,
    ctx: &Ctx,
    session: &DeviceSession,
    action: &'static str,
    project_id: Option<&str>,
    outcome: Outcome,
    reason: Option<&'static str>,
) {
    let request_id = ctx.request_id.clone();
    let (user_id, binding_id) = (
        session.principal.user_id.clone(),
        session.binding_id.clone(),
    );
    let project_id = project_id.map(str::to_owned);
    let written = write(state, move |tx| {
        audit::record_device(
            tx,
            &Event {
                request_id: Some(&request_id),
                action,
                project_id: project_id.as_deref(),
                object_id: Some(&binding_id),
                reason,
                ..Event::default()
            },
            &user_id,
            &binding_id,
            outcome,
        )
    })
    .await;
    if written.is_err() {
        tracing::warn!(request_id = %ctx.request_id, action, "device event could not be audited");
    }
}

/// Validates a device access token at the request's time.
async fn authenticate(
    state: &AppState,
    token: String,
) -> Result<Result<DeviceSession, &'static str>, Fail> {
    let fixed = state.test_clock();
    read(state, move |conn| {
        let now = clock(conn, fixed)?;
        devices::authenticate(conn, &token, &now)
    })
    .await
}

/// A device credential on an endpoint that needs a person's session. The
/// refusal is audited against the device when the token is valid.
pub(crate) async fn refuse_device(state: &AppState, ctx: &Ctx, token: String) -> Response {
    match authenticate(state, token).await {
        Ok(Ok(session)) => {
            record_device(
                state,
                ctx,
                &session,
                "request.session",
                Some(&session.project_id),
                Outcome::Denied,
                Some("session_required"),
            )
            .await;
        }
        _ => {
            record_denial(
                state,
                ctx,
                None,
                "request.session",
                None,
                "session_required",
            )
            .await;
        }
    }
    ctx.error(
        StatusCode::UNAUTHORIZED,
        error_code::SESSION_REQUIRED,
        "this endpoint needs a person's session; device credentials only read status, search and chunks",
    )
}

pub(crate) fn ambiguous(ctx: &Ctx) -> Response {
    ctx.error(
        StatusCode::BAD_REQUEST,
        error_code::AMBIGUOUS_CREDENTIALS,
        "send either a session or a device credential, not both",
    )
}

/// What a request was authenticated with.
pub(crate) enum Credential {
    Session(String),
    Binding(String),
}

impl Credential {
    /// Refuses when the credential was revoked or ran out since the request
    /// was authenticated: a search may take seconds (reranking).
    pub(crate) fn recheck(
        &self,
        conn: &Connection,
        now: &str,
    ) -> rusqlite::Result<Result<(), AuthError>> {
        Ok(match self {
            Self::Session(id) if !sessions::still_open(conn, id)? => {
                Err(AuthError::Unauthenticated)
            }
            Self::Binding(id) if !devices::still_usable(conn, id, now)? => {
                Err(AuthError::CredentialRejected("credential_revoked"))
            }
            _ => Ok(()),
        })
    }
}

/// Set by the MCP endpoint, in this process, on the reads of a request it
/// already authenticated ([`crate::mcp_routes`]). A request from the network
/// cannot carry it.
#[derive(Debug, Clone)]
pub(crate) struct Admitted(pub(crate) DeviceSession);

/// Who reads `status`, `search` and chunks: a person's session (internal
/// channel) or a binding (its project and channel), shown by a device
/// credential or admitted by the MCP endpoint.
pub(crate) enum Reader {
    Person(ActiveSession),
    Device(DeviceSession),
}

impl Reader {
    pub(crate) fn principal(&self) -> &Principal {
        match self {
            Self::Person(session) => &session.principal,
            Self::Device(session) => &session.principal,
        }
    }

    pub(crate) fn channel(&self) -> Channel {
        match self {
            Self::Person(_) => Channel::Internal,
            Self::Device(session) => match session.channel.as_str() {
                "claude_cloud" => Channel::ClaudeCloud,
                "chatgpt" => Channel::Chatgpt,
                _ => Channel::Internal,
            },
        }
    }

    /// Whose budget a read of `project_id` spends: the person, the channel
    /// and the project (PLAN 4.3). Two machines of one person on one
    /// channel share it.
    pub(crate) fn reading(&self, project_id: &str) -> Reading {
        Reading {
            user_id: self.principal().user_id.clone(),
            channel: match self {
                Self::Person(_) => crate::usage::WEB,
                Self::Device(_) => self.channel().as_str(),
            },
            project_id: project_id.to_owned(),
        }
    }

    /// The credential of this request, to ask about again later.
    pub(crate) fn credential(&self) -> Credential {
        match self {
            Self::Person(session) => Credential::Session(session.session_id.clone()),
            Self::Device(session) => Credential::Binding(session.binding_id.clone()),
        }
    }

    /// A device reads only its binding's project; any other answers "not
    /// found", like a project the person cannot see.
    pub(crate) async fn check_project(
        &self,
        state: &AppState,
        ctx: &Ctx,
        action: &'static str,
        project_id: &str,
    ) -> Result<(), Fail> {
        match self {
            Self::Device(session) if session.project_id != project_id => {
                record_device(
                    state,
                    ctx,
                    session,
                    action,
                    Some(project_id),
                    Outcome::Denied,
                    Some("binding_project"),
                )
                .await;
                Err(Fail::Auth(AuthError::NotFound))
            }
            _ => Ok(()),
        }
    }

    /// Audits a denied read (no query, no content).
    pub(crate) async fn record_denial(
        &self,
        state: &AppState,
        ctx: &Ctx,
        action: &'static str,
        project_id: &str,
        reason: &'static str,
    ) {
        match self {
            Self::Person(session) => {
                record_denial(
                    state,
                    ctx,
                    Some(&session.principal),
                    action,
                    Some(project_id),
                    reason,
                )
                .await;
            }
            Self::Device(session) => {
                record_device(
                    state,
                    ctx,
                    session,
                    action,
                    Some(project_id),
                    Outcome::Denied,
                    Some(reason),
                )
                .await;
            }
        }
    }
}

impl FromRequestParts<AppState> for Reader {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        if let Some(Admitted(session)) = parts.extensions.remove::<Admitted>() {
            if let Err(wait) = state.device_limiter().check(session.binding_id.clone()) {
                return Err(rate_limited(&Ctx::from_parts(parts), wait));
            }
            return Ok(Self::Device(session));
        }
        let Some(token) = bearer(&parts.headers) else {
            let Auth(session) = Auth::from_request_parts(parts, state).await?;
            let person = session.principal.user_id.clone();
            if let Err(retry_after_secs) = state.person_limiter().check(person) {
                return Err(rate_limited(&Ctx::from_parts(parts), retry_after_secs));
            }
            return Ok(Self::Person(session));
        };
        device_session(parts, state, token, Purpose::Read)
            .await
            .map(Self::Device)
    }
}

/// The device behind `token`, when its credential was made for `purpose`.
pub(crate) async fn device_session(
    parts: &Parts,
    state: &AppState,
    token: String,
    purpose: Purpose,
) -> Result<DeviceSession, Response> {
    let ctx = Ctx::from_parts(parts);
    if cookie(&parts.headers, state.site().session_cookie()).is_some() {
        return Err(ambiguous(&ctx));
    }
    let session = match authenticate(state, token).await {
        Ok(Ok(session)) => session,
        Ok(Err(code)) => {
            // An expired access token is routine (refresh and retry).
            if code != "token_expired" {
                record_denial(state, &ctx, None, "device.auth", None, code).await;
            }
            return Err(Fail::Auth(AuthError::CredentialRejected(code)).respond(&ctx));
        }
        Err(fail) => return Err(fail.respond(&ctx)),
    };
    if session.purpose != purpose {
        let code = error_code::WRONG_CREDENTIAL_PURPOSE;
        let project = session.project_id.clone();
        record_device(
            state,
            &ctx,
            &session,
            "device.auth",
            Some(&project),
            Outcome::Denied,
            Some(code),
        )
        .await;
        return Err(ctx.error(
            StatusCode::FORBIDDEN,
            code,
            "this credential was made for something else",
        ));
    }
    if let Err(retry_after_secs) = state.device_limiter().check(session.binding_id.clone()) {
        return Err(rate_limited(&ctx, retry_after_secs));
    }
    if session.needs_touch {
        let (id, fixed) = (session.binding_id.clone(), state.test_clock());
        let touched = write(state, move |tx| {
            let now = clock(tx, fixed)?;
            devices::touch(tx, &id, &now)
        })
        .await;
        if touched.is_err() {
            tracing::warn!(request_id = %ctx.request_id, "device activity not recorded");
        }
    }
    Ok(session)
}

// --------------------------------------------------------------- bodies ----

#[derive(Serialize)]
struct PairingBody {
    id: String,
    project_id: String,
    channel: String,
    /// `read` (an AI client) or `sync` (drafts from a folder).
    purpose: &'static str,
    device_label: String,
    state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    device_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    claim_peer: Option<String>,
    expires_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    binding_id: Option<String>,
}

impl From<PairingView> for PairingBody {
    fn from(view: PairingView) -> Self {
        Self {
            id: view.id,
            project_id: view.project_id,
            channel: view.channel,
            purpose: view.purpose.as_str(),
            device_label: view.device_label,
            state: view.state,
            device_name: view.device_name,
            claim_peer: view.claim_peer,
            expires_at: view.expires_at,
            binding_id: view.binding_id,
        }
    }
}

#[derive(Serialize)]
struct PairingReply {
    pairing: PairingBody,
}

#[derive(Serialize)]
pub(crate) struct BindingBody {
    id: String,
    /// `device` (paired with a code) or `client` (signs in with OAuth).
    kind: &'static str,
    project_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    project_name: Option<String>,
    channel: String,
    /// `read` (an AI client) or `sync` (drafts from a folder).
    purpose: &'static str,
    device_label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    device_name: Option<String>,
    status: String,
    created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    expires_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_used_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    revoked_at: Option<String>,
}

impl From<BindingView> for BindingBody {
    fn from(view: BindingView) -> Self {
        Self {
            id: view.id,
            kind: if view.oauth { "client" } else { "device" },
            project_id: view.project_id,
            project_name: view.project_name,
            channel: view.channel,
            purpose: view.purpose.as_str(),
            device_label: view.device_label,
            device_name: view.device_name,
            status: view.status,
            created_at: view.created_at,
            expires_at: view.expires_at,
            last_used_at: view.last_used_at,
            revoked_at: view.revoked_at,
        }
    }
}

#[derive(Serialize)]
struct BindingReply {
    binding: BindingBody,
}

#[derive(Serialize)]
struct BindingsReply {
    bindings: Vec<BindingBody>,
}

/// The credential a device receives. Sent once; the Hub keeps verifiers.
#[derive(Serialize)]
struct CredentialsReply {
    status: &'static str,
    token_type: &'static str,
    binding_id: String,
    project_id: String,
    project_name: String,
    channel: String,
    purpose: &'static str,
    device_label: String,
    access_token: String,
    access_expires_at: String,
    refresh_token: String,
    refresh_expires_at: String,
}

impl From<Credentials> for CredentialsReply {
    fn from(credentials: Credentials) -> Self {
        Self {
            status: "issued",
            token_type: "Bearer",
            binding_id: credentials.binding_id,
            project_id: credentials.project_id,
            project_name: credentials.project_name,
            channel: credentials.channel,
            purpose: credentials.purpose.as_str(),
            device_label: credentials.device_label,
            access_token: credentials.access_token,
            access_expires_at: credentials.access_expires_at,
            refresh_token: credentials.refresh_token,
            refresh_expires_at: credentials.refresh_expires_at,
        }
    }
}

#[derive(Serialize)]
struct ChannelsReply {
    /// Cloud channels open for the project (`internal` is always open).
    channels: Vec<String>,
    /// Cloud channels an admin may open.
    available: &'static [&'static str],
}

// ------------------------------------------------- person (session) side ----

/// `read` when absent: programs older than L11 only read.
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PurposeBody {
    #[default]
    Read,
    Sync,
}

impl From<PurposeBody> for Purpose {
    fn from(body: PurposeBody) -> Self {
        match body {
            PurposeBody::Read => Self::Read,
            PurposeBody::Sync => Self::Sync,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewPairingBody {
    project_id: String,
    channel: String,
    /// What the device will do with its credential.
    #[serde(default)]
    purpose: PurposeBody,
    device_label: String,
}

#[derive(Serialize)]
struct IssuedReply {
    pairing: IssuedBody,
}

#[derive(Serialize)]
struct IssuedBody {
    id: String,
    /// Shown once to the person, who types it into the device.
    code: String,
    project_id: String,
    channel: String,
    purpose: &'static str,
    device_label: String,
    state: &'static str,
    expires_at: String,
    /// The address the device must use to reach this Hub.
    hub_url: String,
}

pub(crate) async fn issue_pairing(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    ApiJson(body): ApiJson<NewPairingBody>,
) -> Response {
    let result = async {
        let actor = session.principal.clone();
        let (request_id, fixed) = (ctx.request_id.clone(), state.test_clock());
        let issued = write(&state, move |tx| {
            let now = clock(tx, fixed)?;
            devices::issue_pairing(
                tx,
                &actor,
                &NewPairing {
                    project_id: &body.project_id,
                    channel: &body.channel,
                    purpose: body.purpose.into(),
                    device_label: &body.device_label,
                },
                &now,
                Some(&request_id),
            )
        })
        .await??;
        let reply = IssuedReply {
            pairing: IssuedBody {
                id: issued.id,
                code: issued.code,
                project_id: issued.project_id,
                channel: issued.channel,
                purpose: issued.purpose.as_str(),
                device_label: issued.device_label,
                state: "issued",
                expires_at: issued.expires_at,
                hub_url: state.site().base_url().to_owned(),
            },
        };
        Ok((StatusCode::CREATED, Json(reply)).into_response())
    }
    .await;
    respond(&ctx, result)
}

pub(crate) async fn get_pairing(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(pairing_id): Path<String>,
) -> Response {
    let result = async {
        let (actor, fixed) = (session.principal.clone(), state.test_clock());
        let view = read(&state, move |conn| {
            let now = clock(conn, fixed)?;
            devices::get_pairing(conn, &actor, &pairing_id, &now)
        })
        .await??;
        Ok(Json(PairingReply {
            pairing: view.into(),
        })
        .into_response())
    }
    .await;
    respond(&ctx, result)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConfirmBody {
    /// The project the page shows; another project cancels the pairing.
    project_id: String,
}

pub(crate) async fn confirm_pairing(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(pairing_id): Path<String>,
    ApiJson(body): ApiJson<ConfirmBody>,
) -> Response {
    let result = async {
        let actor = session.principal.clone();
        let (request_id, fixed) = (ctx.request_id.clone(), state.test_clock());
        let binding = write(&state, move |tx| {
            let now = clock(tx, fixed)?;
            devices::confirm(
                tx,
                &actor,
                &pairing_id,
                &body.project_id,
                &now,
                Some(&request_id),
            )
        })
        .await??;
        Ok((
            StatusCode::CREATED,
            Json(BindingReply {
                binding: binding.into(),
            }),
        )
            .into_response())
    }
    .await;
    respond(&ctx, result)
}

pub(crate) async fn cancel_pairing(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(pairing_id): Path<String>,
) -> Response {
    let result = async {
        let actor = session.principal.clone();
        let (request_id, fixed) = (ctx.request_id.clone(), state.test_clock());
        let view = write(&state, move |tx| {
            let now = clock(tx, fixed)?;
            devices::cancel(tx, &actor, &pairing_id, &now, Some(&request_id))
        })
        .await??;
        Ok(Json(PairingReply {
            pairing: view.into(),
        })
        .into_response())
    }
    .await;
    respond(&ctx, result)
}

pub(crate) async fn list_bindings(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
) -> Response {
    let result = async {
        let (actor, fixed) = (session.principal.clone(), state.test_clock());
        let views = read(&state, move |conn| {
            let now = clock(conn, fixed)?;
            devices::list_bindings(conn, &actor, &now)
        })
        .await?;
        Ok(Json(BindingsReply {
            bindings: views.into_iter().map(BindingBody::from).collect(),
        })
        .into_response())
    }
    .await;
    respond(&ctx, result)
}

pub(crate) async fn revoke_binding(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(binding_id): Path<String>,
) -> Response {
    let result = async {
        let actor = session.principal.clone();
        let (request_id, fixed) = (ctx.request_id.clone(), state.test_clock());
        let view = write(&state, move |tx| {
            let now = clock(tx, fixed)?;
            devices::revoke_binding(tx, &actor, &binding_id, &now, Some(&request_id))
        })
        .await??;
        Ok(Json(BindingReply {
            binding: view.into(),
        })
        .into_response())
    }
    .await;
    respond(&ctx, result)
}

pub(crate) async fn get_project_channels(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(project_id): Path<String>,
) -> Response {
    let result = async {
        let actor = session.principal.clone();
        let channels = read(&state, move |conn| {
            devices::get_project_channels(conn, &actor, &project_id)
        })
        .await??;
        Ok(Json(ChannelsReply {
            channels,
            available: devices::CLOUD_CHANNELS,
        })
        .into_response())
    }
    .await;
    respond(&ctx, result)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ChannelsBody {
    channels: Vec<String>,
}

pub(crate) async fn set_project_channels(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(project_id): Path<String>,
    ApiJson(body): ApiJson<ChannelsBody>,
) -> Response {
    let result = async {
        let actor = session.principal.clone();
        let request_id = ctx.request_id.clone();
        let channels = write(&state, move |tx| {
            devices::set_project_channels(
                tx,
                &actor,
                &project_id,
                &body.channels,
                Some(&request_id),
            )
        })
        .await??;
        Ok(Json(ChannelsReply {
            channels,
            available: devices::CLOUD_CHANNELS,
        })
        .into_response())
    }
    .await;
    respond(&ctx, result)
}

#[derive(Serialize)]
struct DocumentChannelsReply {
    document: DocumentChannelsBody,
}

#[derive(Serialize)]
struct DocumentChannelsBody {
    id: String,
    classification: String,
    allowed_channels: Vec<String>,
}

pub(crate) async fn set_document_channels(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path((project_id, document_id)): Path<(String, String)>,
    ApiJson(body): ApiJson<ChannelsBody>,
) -> Response {
    let result = async {
        let actor = session.principal.clone();
        let request_id = ctx.request_id.clone();
        let shared = write(&state, move |tx| {
            devices::set_document_channels(
                tx,
                &actor,
                &project_id,
                &document_id,
                &body.channels,
                Some(&request_id),
            )
        })
        .await??;
        Ok(Json(DocumentChannelsReply {
            document: DocumentChannelsBody {
                id: shared.document_id,
                classification: shared.classification,
                allowed_channels: shared.allowed_channels,
            },
        })
        .into_response())
    }
    .await;
    respond(&ctx, result)
}

// ------------------------------------------------- device (no session) ----

/// The device routes take no cookie: a browser session cannot be used to
/// claim, redeem or refresh on someone's behalf.
fn refuse_cookie(state: &AppState, ctx: &Ctx, headers: &HeaderMap) -> Option<Response> {
    cookie(headers, state.site().session_cookie()).map(|_| ambiguous(ctx))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ClaimBody {
    code: String,
    project_id: String,
    /// What the device will do with its credential; a code made for
    /// something else is cancelled.
    #[serde(default)]
    purpose: PurposeBody,
    device_name: String,
    claim_challenge: String,
}

#[derive(Serialize)]
struct ClaimedReply {
    pairing: ClaimedBody,
}

#[derive(Serialize)]
struct ClaimedBody {
    id: String,
    project_id: String,
    channel: String,
    purpose: &'static str,
    device_label: String,
    state: &'static str,
    expires_at: String,
}

pub(crate) async fn claim(
    State(state): State<AppState>,
    ctx: Ctx,
    headers: HeaderMap,
    ApiJson(body): ApiJson<ClaimBody>,
) -> Response {
    if let Some(refused) = refuse_cookie(&state, &ctx, &headers) {
        return refused;
    }
    if let Err(retry_after_secs) = state.claim_limiter().check(ctx.peer) {
        record_denial(&state, &ctx, None, "pairing.claim", None, "rate_limited").await;
        return rate_limited(&ctx, retry_after_secs);
    }
    let result = async {
        let peer = ctx.peer.map(|ip| ip.to_string());
        let (request_id, fixed) = (ctx.request_id.clone(), state.test_clock());
        let claimed = write(&state, move |tx| {
            let now = clock(tx, fixed)?;
            devices::claim(
                tx,
                &Claim {
                    code: &body.code,
                    project_id: &body.project_id,
                    purpose: body.purpose.into(),
                    device_name: &body.device_name,
                    claim_challenge: &body.claim_challenge,
                    peer: peer.as_deref(),
                },
                &now,
                Some(&request_id),
            )
        })
        .await??;
        Ok(Json(ClaimedReply {
            pairing: ClaimedBody {
                id: claimed.id,
                project_id: claimed.project_id,
                channel: claimed.channel,
                purpose: claimed.purpose.as_str(),
                device_label: claimed.device_label,
                state: "claimed",
                expires_at: claimed.expires_at,
            },
        })
        .into_response())
    }
    .await;
    respond(&ctx, result)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RedeemBody {
    claim_secret: String,
}

#[derive(Serialize)]
struct PendingReply {
    status: &'static str,
    expires_at: String,
    retry_after_secs: u64,
}

pub(crate) async fn redeem(
    State(state): State<AppState>,
    ctx: Ctx,
    headers: HeaderMap,
    Path(pairing_id): Path<String>,
    ApiJson(body): ApiJson<RedeemBody>,
) -> Response {
    if let Some(refused) = refuse_cookie(&state, &ctx, &headers) {
        return refused;
    }
    if let Err(retry_after_secs) = state.redeem_limiter().check(ctx.peer) {
        return rate_limited(&ctx, retry_after_secs);
    }
    let result = async {
        let (request_id, fixed) = (ctx.request_id.clone(), state.test_clock());
        let redeemed = write(&state, move |tx| {
            let now = clock(tx, fixed)?;
            devices::redeem(tx, &pairing_id, &body.claim_secret, &now, Some(&request_id))
        })
        .await??;
        Ok(match redeemed {
            Redeemed::Pending { expires_at } => {
                let mut response = (
                    StatusCode::ACCEPTED,
                    Json(PendingReply {
                        status: "pending",
                        expires_at,
                        retry_after_secs: REDEEM_POLL_SECS,
                    }),
                )
                    .into_response();
                response
                    .headers_mut()
                    .insert(header::RETRY_AFTER, HeaderValue::from(REDEEM_POLL_SECS));
                response
            }
            Redeemed::Issued(credentials) => {
                Json(CredentialsReply::from(credentials)).into_response()
            }
        })
    }
    .await;
    respond(&ctx, result)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RefreshBody {
    refresh_token: String,
}

pub(crate) async fn refresh_token(
    State(state): State<AppState>,
    ctx: Ctx,
    headers: HeaderMap,
    ApiJson(body): ApiJson<RefreshBody>,
) -> Response {
    if let Some(refused) = refuse_cookie(&state, &ctx, &headers) {
        return refused;
    }
    if let Err(retry_after_secs) = state.refresh_limiter().check(ctx.peer) {
        return rate_limited(&ctx, retry_after_secs);
    }
    let result = async {
        let (request_id, fixed) = (ctx.request_id.clone(), state.test_clock());
        let credentials = write(&state, move |tx| {
            let now = clock(tx, fixed)?;
            devices::refresh(tx, &body.refresh_token, &now, Some(&request_id))
        })
        .await??;
        Ok(Json(CredentialsReply::from(credentials)).into_response())
    }
    .await;
    respond(&ctx, result)
}

#[derive(Serialize)]
struct RevokedReply {
    binding: RevokedBody,
}

#[derive(Serialize)]
struct RevokedBody {
    id: String,
    status: &'static str,
}

/// `POST /device/revoke`: the device ends its own binding with its access
/// token (`rag-bridge disconnect`, L06-T03). Only a device credential is
/// accepted; a person revokes from the Web (`POST /bindings/{id}/revoke`).
/// An expired access token answers `token_expired`, so the device renews
/// and asks again; a revoked one answers `credential_revoked`.
pub(crate) async fn revoke_self(
    State(state): State<AppState>,
    ctx: Ctx,
    headers: HeaderMap,
) -> Response {
    let token = bearer(&headers).unwrap_or_default();
    if token.is_empty() {
        return ctx.error(
            StatusCode::UNAUTHORIZED,
            error_code::DEVICE_CREDENTIAL_REQUIRED,
            "send this device's access token; a person revokes a device from the Web",
        );
    }
    if let Some(refused) = refuse_cookie(&state, &ctx, &headers) {
        return refused;
    }
    let result = async {
        let session = match authenticate(&state, token).await? {
            Ok(session) => session,
            Err(code) => {
                if code != "token_expired" {
                    record_denial(&state, &ctx, None, "device.revoke", None, code).await;
                }
                return Err(Fail::Auth(AuthError::CredentialRejected(code)));
            }
        };
        if let Err(retry_after_secs) = state.device_limiter().check(session.binding_id.clone()) {
            return Ok(rate_limited(&ctx, retry_after_secs));
        }
        let binding_id = session.binding_id.clone();
        let (request_id, fixed) = (ctx.request_id.clone(), state.test_clock());
        write(&state, move |tx| {
            let now = clock(tx, fixed)?;
            devices::revoke_own(tx, &session, &now, Some(&request_id))
        })
        .await?;
        Ok(Json(RevokedReply {
            binding: RevokedBody {
                id: binding_id,
                status: "revoked",
            },
        })
        .into_response())
    }
    .await;
    respond(&ctx, result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(value).expect("header"),
        );
        headers
    }

    #[test]
    fn bearer_reads_the_scheme_in_any_case_and_refuses_other_schemes() {
        assert_eq!(bearer(&HeaderMap::new()), None);
        assert_eq!(bearer(&headers("Bearer abc")).as_deref(), Some("abc"));
        assert_eq!(bearer(&headers("bearer  abc ")).as_deref(), Some("abc"));
        assert_eq!(bearer(&headers("Basic abc")).as_deref(), Some(""));
        assert_eq!(bearer(&headers("Bearer")).as_deref(), Some(""));
    }
}
