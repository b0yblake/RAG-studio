//! MCP over HTTPS (L09, ADR 0003): `POST /mcp/projects/{project_id}` for AI
//! clients that sign in with OAuth, the resource's public metadata, and the
//! Web side of it: which clients a person allowed, and which person at the
//! identity provider an account is.
//!
//! Every request stands on its own access token. The order is: the `Host`
//! (for all routes), the `Origin` if a browser sent one, the token, then
//! what the Hub itself says about the person, the client and the project.
//! Only then does the MCP server see the request, without the token. A tool
//! call goes through the same read endpoints as the bridge on machine B
//! ([`crate::search_routes`]), so both transports give the same replies
//! under the same rights and budgets.
//!
//! A Web session cookie or a device credential is not accepted here, and an
//! access token of the identity provider is not accepted anywhere else. When
//! the provider cannot be reached the answer is 503, never anonymous access.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{any, get, post};
use http_body_util::BodyExt;
use rag_auth::audit::Outcome;
use rag_auth::devices::{self, DeviceSession};
use rag_auth::oauth::{self, Bearer, Client};
use rag_core::api::{self, error_code};
use rag_mcp_http::McpService;
use rag_mcp_http::issuer::Issuer;
use rag_mcp_http::resource::{Challenge, Resource};
use rag_mcp_http::token::{self, Refusal};
use rag_mcp_tools::server::{Hub, Target, Trip};
use rag_mcp_tools::{Origin, Request as Read, ToolError, bridge_error};
use rmcp::RoleServer;
use rmcp::service::RequestContext;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tower::ServiceExt;

use crate::device_routes::{Admitted, BindingBody, ambiguous, bearer, record_device};
use crate::routes::{
    ApiJson, Auth, Fail, clock, cookie, rate_limited, read, record_denial, respond, write,
};
use crate::server::{AppState, Arrived, Ctx, RequestId};

/// Requests one allowed client may have running for one project at a time.
/// There are no MCP sessions to count, so this is the limit on what a
/// client holds open.
pub const IN_FLIGHT: usize = 8;
/// Seconds a client waits after the provider could not be reached.
const PROVIDER_RETRY_SECS: u64 = 30;

/// The identity provider and the AI clients of the Hub's configuration.
pub struct OAuth {
    pub issuer: Issuer,
    pub clients: Vec<Client>,
}

impl std::fmt::Debug for OAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuth")
            .field("issuer", &self.issuer.id())
            .field("clients", &self.clients)
            .finish()
    }
}

// ----------------------------------------------------------- endpoint ----

/// How a tool call of an admitted request reads the Hub: through the read
/// endpoints, in this process.
#[derive(Clone)]
struct InProcess {
    reads: Router,
}

/// What the endpoint found out about the caller, for the tool calls of the
/// same request.
#[derive(Clone)]
struct Caller {
    session: DeviceSession,
    request_id: RequestId,
    arrived: Option<Arrived>,
}

impl Hub for InProcess {
    type Access = Caller;

    fn access(&self, ctx: &RequestContext<RoleServer>) -> Result<(Target, Caller), ToolError> {
        let caller = ctx
            .extensions
            .get::<axum::http::request::Parts>()
            .and_then(|parts| parts.extensions.get::<Caller>())
            .ok_or_else(|| ToolError::new("hub_refused", "the request was not admitted"))?;
        let target = Target {
            project_id: caller.session.project_id.clone(),
            channel: caller.session.channel.clone(),
        };
        Ok((target, caller.clone()))
    }

    async fn read(&self, caller: Caller, read: Read) -> (Result<Value, ToolError>, Option<Trip>) {
        let (trace, started) = (caller.request_id.0.clone(), Instant::now());
        let reply = self.fetch(caller, read).await;
        let trip = Trip {
            trace,
            hub: started.elapsed(),
            network: None,
        };
        (reply, Some(trip))
    }

    fn log(&self, line: &str) {
        tracing::info!(target: "rag_hub::mcp", "{line}");
    }
}

impl InProcess {
    async fn fetch(&self, caller: Caller, read: Read) -> Result<Value, ToolError> {
        let lost = || ToolError::new("bad_reply", "the Hub sent an unreadable reply");
        let mut request = Request::builder()
            .method(read.method)
            .uri(read.path)
            .header(header::CONTENT_TYPE, "application/json")
            .body(read.body.map_or_else(Body::empty, Body::from))
            .map_err(|_| lost())?;
        request.extensions_mut().insert(caller.request_id);
        if let Some(arrived) = caller.arrived {
            request.extensions_mut().insert(arrived);
        }
        request.extensions_mut().insert(Admitted(caller.session));
        let response = match self.reads.clone().oneshot(request).await {
            Ok(response) => response,
            Err(infallible) => match infallible {},
        };
        let status = response.status();
        let body = response
            .into_body()
            .collect()
            .await
            .map_err(|_| lost())?
            .to_bytes();
        let reply: Value = serde_json::from_slice(&body).map_err(|_| lost())?;
        if status == StatusCode::OK {
            return Ok(reply);
        }
        let origin = if matches!(status.as_u16(), 502..=504) {
            Origin::Network
        } else {
            Origin::Refused
        };
        // The device words for "allow it again" do not fit a client that
        // signed in with OAuth.
        let code = match reply["error"]["code"].as_str() {
            Some("credential_revoked" | "credential_expired") => Some("client_not_allowed"),
            code => code,
        };
        Err(bridge_error(
            origin,
            code,
            &format!("the Hub refused the request (HTTP {})", status.as_u16()),
        ))
    }
}

/// One running request of a binding; dropped when it ends or is cancelled.
struct Running {
    counts: Arc<Mutex<HashMap<String, usize>>>,
    binding_id: String,
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = counts.get_mut(&self.binding_id) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&self.binding_id);
            }
        }
    }
}

#[derive(Clone)]
struct Endpoint {
    state: AppState,
    service: McpService<InProcess>,
    counts: Arc<Mutex<HashMap<String, usize>>>,
}

impl Endpoint {
    fn start(&self, binding_id: &str) -> Option<Running> {
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        let count = counts.entry(binding_id.to_owned()).or_default();
        if *count >= IN_FLIGHT {
            return None;
        }
        *count += 1;
        Some(Running {
            counts: Arc::clone(&self.counts),
            binding_id: binding_id.to_owned(),
        })
    }
}

/// The routes outside the REST API: no session, no origin guard of the Web
/// app; each request brings its own token.
pub(crate) fn mcp_routes(state: AppState) -> Router<AppState> {
    let reads = Router::new()
        .route(api::SEARCH_PATH, post(crate::search_routes::search))
        .route(api::STATUS_PATH, get(crate::search_routes::status))
        .route(api::CHUNK_PATH, get(crate::search_routes::get_chunk))
        .with_state(state.clone());
    let endpoint = Endpoint {
        state,
        service: rag_mcp_http::service(InProcess { reads }),
        counts: Arc::default(),
    };
    Router::new()
        .route(
            api::MCP_PATH,
            any(move |ctx: Ctx, path: Path<String>, request: Request| {
                let endpoint = endpoint.clone();
                async move { mcp(endpoint, ctx, path.0, request).await }
            }),
        )
        .route(api::MCP_METADATA_PATH, get(metadata))
}

fn off(ctx: &Ctx) -> Response {
    ctx.error(
        StatusCode::NOT_IMPLEMENTED,
        error_code::MCP_OFF,
        "this Hub is not configured for MCP over HTTPS",
    )
}

fn not_found(ctx: &Ctx) -> Response {
    Fail::Auth(rag_auth::AuthError::NotFound).respond(ctx)
}

/// Public and the same for every well-formed id: it says where to sign in,
/// not whether the project exists.
async fn metadata(
    State(state): State<AppState>,
    ctx: Ctx,
    Path(project_id): Path<String>,
) -> Response {
    let Some(oauth) = state.oauth() else {
        return off(&ctx);
    };
    match Resource::new(state.site().base_url(), &project_id) {
        Some(resource) => Json(resource.metadata(oauth.issuer.id())).into_response(),
        None => not_found(&ctx),
    }
}

fn challenged(
    ctx: &Ctx,
    resource: &Resource,
    status: StatusCode,
    code: &str,
    message: &str,
    why: Challenge,
) -> Response {
    let mut response = ctx.error(status, code, message);
    response
        .headers_mut()
        .insert(header::WWW_AUTHENTICATE, resource.challenge(why));
    response
}

/// The access token of a request, or the refusal. Only one `Authorization`
/// header, only the Bearer scheme; never the URL, a cookie or a session id.
fn access_token(
    state: &AppState,
    ctx: &Ctx,
    resource: &Resource,
    headers: &HeaderMap,
) -> Result<String, Response> {
    let token = bearer(headers).filter(|token| !token.is_empty());
    let Some(token) = token else {
        return Err(challenged(
            ctx,
            resource,
            StatusCode::UNAUTHORIZED,
            error_code::ACCESS_TOKEN_REQUIRED,
            "sign in with the organisation's identity provider and send its access token",
            Challenge::Missing,
        ));
    };
    if headers.get_all(header::AUTHORIZATION).iter().count() > 1
        || cookie(headers, state.site().session_cookie()).is_some()
    {
        return Err(ambiguous(ctx));
    }
    Ok(token)
}

async fn admit(
    state: &AppState,
    ctx: &Ctx,
    project_id: &str,
    headers: &HeaderMap,
) -> Result<DeviceSession, Response> {
    let oauth = state.oauth().ok_or_else(|| off(ctx))?;
    let resource =
        Resource::new(state.site().base_url(), project_id).ok_or_else(|| not_found(ctx))?;
    // A page of another site must not use the endpoint through a browser
    // (PLAN L09-T01). Clients that are not browsers send no Origin.
    if let Some(origin) = headers.get(header::ORIGIN)
        && !origin
            .to_str()
            .is_ok_and(|origin| state.site().origin_allowed(origin))
    {
        record_denial(state, ctx, None, "mcp.origin", None, "origin_rejected").await;
        return Err(ctx.error(
            StatusCode::FORBIDDEN,
            error_code::ORIGIN_REJECTED,
            "this origin may not use the MCP endpoint",
        ));
    }
    let token = access_token(state, ctx, &resource, headers)?;
    let identity = match token::verify(&oauth.issuer, &token, &resource.url).await {
        Ok(identity) => identity,
        Err(Refusal::Token(code)) => {
            // An expired token is routine: the client renews and retries.
            if code != "token_expired" {
                record_denial(state, ctx, None, "mcp.auth", None, code).await;
            }
            return Err(challenged(
                ctx,
                &resource,
                StatusCode::UNAUTHORIZED,
                code,
                "the access token was refused",
                Challenge::Invalid(code),
            ));
        }
        Err(Refusal::Scope) => {
            let code = error_code::INSUFFICIENT_SCOPE;
            record_denial(state, ctx, None, "mcp.auth", None, code).await;
            return Err(challenged(
                ctx,
                &resource,
                StatusCode::FORBIDDEN,
                code,
                "the access token does not carry the scope this endpoint needs",
                Challenge::Scope,
            ));
        }
        Err(Refusal::IssuerUnavailable) => {
            let mut response = ctx.error(
                StatusCode::SERVICE_UNAVAILABLE,
                error_code::IDENTITY_PROVIDER_UNAVAILABLE,
                "the identity provider cannot be reached, so no access token can be checked",
            );
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(PROVIDER_RETRY_SECS));
            return Err(response);
        }
    };
    let refuse = async |code: &'static str| {
        record_denial(state, ctx, None, "mcp.auth", Some(project_id), code).await;
        ctx.error(
            StatusCode::FORBIDDEN,
            code,
            "RAG Studio does not let this client read this project for this person; see Connections there",
        )
    };
    let Some(client) = oauth.clients.iter().find(|c| c.id == identity.client_id) else {
        return Err(refuse("client_not_registered").await);
    };
    let (issuer, client, project) = (
        oauth.issuer.id().to_owned(),
        client.clone(),
        project_id.to_owned(),
    );
    let fixed = state.test_clock();
    let found = read(state, move |conn| {
        let now = clock(conn, fixed)?;
        let bearer = Bearer {
            issuer: &issuer,
            subject: &identity.subject,
            client: &client,
        };
        oauth::authenticate(conn, &bearer, &project, &now)
    })
    .await
    .map_err(|fail| fail.respond(ctx))?;
    match found {
        Ok(session) => Ok(session),
        Err(code) => Err(refuse(code).await),
    }
}

async fn mcp(endpoint: Endpoint, ctx: Ctx, project_id: String, mut request: Request) -> Response {
    let state = &endpoint.state;
    let session = match admit(state, &ctx, &project_id, request.headers()).await {
        Ok(session) => session,
        Err(refused) => return refused,
    };
    if let Err(retry_after_secs) = state.mcp_limiter().check(session.binding_id.clone()) {
        return rate_limited(&ctx, retry_after_secs);
    }
    let Some(_running) = endpoint.start(&session.binding_id) else {
        record_device(
            state,
            &ctx,
            &session,
            "mcp.request",
            Some(&project_id),
            Outcome::Denied,
            Some("too_many_running"),
        )
        .await;
        return rate_limited(&ctx, 1);
    };
    if session.needs_touch {
        let (id, fixed) = (session.binding_id.clone(), state.test_clock());
        let touched = write(state, move |tx| {
            let now = clock(tx, fixed)?;
            devices::touch(tx, &id, &now)
        })
        .await;
        if touched.is_err() {
            tracing::warn!(request_id = %ctx.request_id, "client activity not recorded");
        }
    }
    // The token has done its work: nothing after this line can pass it on.
    request.headers_mut().remove(header::AUTHORIZATION);
    request.headers_mut().remove(header::COOKIE);
    let arrived = request.extensions().get::<Arrived>().copied();
    request.extensions_mut().insert(Caller {
        session,
        request_id: RequestId(ctx.request_id.clone()),
        arrived,
    });
    endpoint.service.handle(request).await.map(Body::new)
}

// --------------------------------------------------------- Web (session) ----

#[derive(Serialize)]
struct OfferReply {
    /// MCP over HTTPS is configured on this Hub.
    enabled: bool,
    /// The address an AI client is given, for this project only.
    #[serde(skip_serializing_if = "Option::is_none")]
    mcp_url: Option<String>,
    identity_linked: bool,
    clients: Vec<ClientBody>,
}

#[derive(Serialize)]
struct ClientBody {
    id: String,
    label: &'static str,
    channel: &'static str,
    /// The project opened this client's channel.
    channel_open: bool,
    /// What the person allowed it for this project, with the last request
    /// the Hub took from it. Absent when nothing is allowed.
    #[serde(skip_serializing_if = "Option::is_none")]
    permission: Option<BindingBody>,
}

pub(crate) async fn list_clients(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(project_id): Path<String>,
) -> Response {
    let result = async {
        let actor = session.principal.clone();
        let (project, fixed) = (project_id.clone(), state.test_clock());
        let known = state.oauth().cloned();
        let offer = read(&state, move |conn| {
            let now = clock(conn, fixed)?;
            let (issuer, clients) = known
                .as_ref()
                .map_or(("", &[][..]), |o| (o.issuer.id(), &o.clients[..]));
            oauth::offer(conn, &actor, &project, issuer, clients, &now)
        })
        .await??;
        let Some(oauth) = state.oauth() else {
            return Ok(Json(OfferReply {
                enabled: false,
                mcp_url: None,
                identity_linked: false,
                clients: Vec::new(),
            })
            .into_response());
        };
        Ok(Json(OfferReply {
            enabled: true,
            mcp_url: Resource::new(state.site().base_url(), &project_id).map(|r| r.url),
            identity_linked: offer.identity_linked,
            clients: oauth
                .clients
                .iter()
                .zip(offer.permissions)
                .map(|(client, permission)| ClientBody {
                    id: client.id.clone(),
                    label: client.label,
                    channel: client.channel,
                    channel_open: offer.open_channels.iter().any(|c| c == client.channel),
                    permission: permission.map(BindingBody::from),
                })
                .collect(),
        })
        .into_response())
    }
    .await;
    respond(&ctx, result)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AllowBody {
    client: String,
}

#[derive(Serialize)]
struct AllowedReply {
    binding: BindingBody,
}

/// The person allows a registered client to read the project as them. The
/// same permission is listed and revoked with the person's devices.
pub(crate) async fn allow_client(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(project_id): Path<String>,
    ApiJson(body): ApiJson<AllowBody>,
) -> Response {
    let Some(oauth) = state.oauth().cloned() else {
        return off(&ctx);
    };
    let result = async {
        let client = oauth
            .clients
            .iter()
            .find(|c| c.id == body.client)
            .cloned()
            .ok_or(rag_auth::AuthError::Invalid("invalid_client"))?;
        let actor = session.principal.clone();
        let (request_id, fixed) = (ctx.request_id.clone(), state.test_clock());
        let issuer = oauth.issuer.id().to_owned();
        let binding = write(&state, move |tx| {
            let now = clock(tx, fixed)?;
            oauth::allow(
                tx,
                &actor,
                &project_id,
                &client,
                &issuer,
                &now,
                Some(&request_id),
            )
        })
        .await??;
        Ok((
            StatusCode::CREATED,
            Json(AllowedReply {
                binding: binding.into(),
            }),
        )
            .into_response())
    }
    .await;
    respond(&ctx, result)
}

#[derive(Serialize)]
struct IdentityReply {
    identity: IdentityBody,
}

#[derive(Serialize)]
struct IdentityBody {
    issuer: String,
    subject: Option<String>,
}

pub(crate) async fn get_identity(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(user_id): Path<String>,
) -> Response {
    let Some(issuer) = state.oauth().map(|o| o.issuer.id().to_owned()) else {
        return off(&ctx);
    };
    let result = async {
        let (actor, at) = (session.principal.clone(), issuer.clone());
        let subject = read(&state, move |conn| {
            oauth::get_identity(conn, &actor, &user_id, &at)
        })
        .await??;
        Ok(Json(IdentityReply {
            identity: IdentityBody { issuer, subject },
        })
        .into_response())
    }
    .await;
    respond(&ctx, result)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetIdentityBody {
    /// The person's `sub` at the identity provider; `null` unlinks.
    subject: Option<String>,
}

pub(crate) async fn set_identity(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(user_id): Path<String>,
    ApiJson(body): ApiJson<SetIdentityBody>,
) -> Response {
    let Some(issuer) = state.oauth().map(|o| o.issuer.id().to_owned()) else {
        return off(&ctx);
    };
    let result = async {
        let (actor, at) = (session.principal.clone(), issuer.clone());
        let (request_id, fixed) = (ctx.request_id.clone(), state.test_clock());
        let subject = body.subject.map(|s| s.trim().to_owned());
        let wanted = subject.clone();
        write(&state, move |tx| {
            let now = clock(tx, fixed)?;
            oauth::set_identity(
                tx,
                &actor,
                &user_id,
                &at,
                wanted.as_deref(),
                &now,
                Some(&request_id),
            )
        })
        .await??;
        Ok(Json(IdentityReply {
            identity: IdentityBody { issuer, subject },
        })
        .into_response())
    }
    .await;
    respond(&ctx, result)
}
