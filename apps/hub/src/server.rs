//! HTTP router and shared state.

use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use axum::Router;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{any, get};
use rag_core::api::{
    self, ApiError, ErrorBody, HEALTH_PATH, Health, READY_PATH, Readiness, VERSION_PATH,
    error_code, readiness_reason,
};
use rag_core::version::BuildInfo;
use rag_store::Store;
use tower::ServiceExt;
use tower_http::services::ServeDir;

use crate::limiter::{self, Limiter, LoginLimiter};
use crate::mcp_routes::OAuth;
use crate::site::{Profile, Site};
use crate::turns::{SearchLimits, Turns};

/// Largest request body the API accepts.
pub const MAX_BODY_BYTES: usize = 64 * 1024;

const MINUTE: std::time::Duration = std::time::Duration::from_secs(60);

/// Address of the TCP peer, set by the accept loop. Absent in in-process
/// tests.
#[derive(Debug, Clone, Copy)]
pub struct PeerAddr(pub SocketAddr);

#[derive(Clone)]
enum StoreSlot {
    Starting,
    Ready(Arc<Store>),
    Failed,
    Closed,
}

struct Inner {
    build: BuildInfo,
    site: Site,
    login_limiter: LoginLimiter,
    /// Pairing claims, redemptions and token refreshes per address, and
    /// reads per device binding (L05).
    claim_limiter: LoginLimiter,
    redeem_limiter: LoginLimiter,
    refresh_limiter: LoginLimiter,
    device_limiter: Limiter<String>,
    /// MCP messages per binding (L09).
    mcp_limiter: Limiter<String>,
    /// The identity provider and AI clients of MCP over HTTPS; unset when
    /// the Hub is not configured for it.
    oauth: OnceLock<Arc<OAuth>>,
    /// Reads per signed-in person, and bytes of what each identity reads
    /// per channel and project (L08, K06).
    person_limiter: Limiter<String>,
    byte_limiter: Limiter<crate::usage::Reading>,
    /// What reading cost since the Hub started.
    usage: crate::usage::Usage,
    /// Where the time of reads went since the Hub started (L13).
    measures: crate::measure::Measures,
    /// Whose search runs next (L13).
    turns: Arc<Turns>,
    /// Limits a test may change; release builds have the default ones.
    #[cfg(debug_assertions)]
    search_limits: RwLock<SearchLimits>,
    slot: RwLock<StoreSlot>,
    shutting_down: AtomicBool,
    /// Wakes the publish worker when a job is accepted.
    worker_wake: tokio::sync::Notify,
    /// Signs `get_chunk` cursors; lives only in this process, so a restart
    /// invalidates every cursor. `None` only if the system RNG failed:
    /// chunk reads then fail closed.
    cursor_key: Option<rag_search::CursorKey>,
    /// The embedding model (L07): off, loading, ready or failed.
    models: crate::models::Models,
    /// Fixed UTC time for rule effective dates (K03 tests). Debug builds
    /// only; release builds always read the system clock.
    #[cfg(debug_assertions)]
    test_clock: RwLock<Option<String>>,
}

/// State shared by every request. Cheap to clone.
#[derive(Clone)]
pub struct AppState {
    inner: Arc<Inner>,
}

impl AppState {
    pub fn new(build: BuildInfo, site: Site) -> Self {
        Self {
            inner: Arc::new(Inner {
                build,
                site,
                login_limiter: LoginLimiter::default(),
                claim_limiter: Limiter::new(limiter::CLAIMS_PER_MINUTE, MINUTE),
                redeem_limiter: Limiter::new(limiter::REDEEMS_PER_MINUTE, MINUTE),
                refresh_limiter: Limiter::new(limiter::REFRESHES_PER_MINUTE, MINUTE),
                device_limiter: Limiter::new(limiter::DEVICE_READS_PER_MINUTE, MINUTE),
                mcp_limiter: Limiter::new(limiter::MCP_MESSAGES_PER_MINUTE, MINUTE),
                oauth: OnceLock::new(),
                person_limiter: Limiter::new(limiter::PERSON_READS_PER_MINUTE, MINUTE),
                byte_limiter: Limiter::new(limiter::READ_BYTES_PER_MINUTE, MINUTE),
                usage: crate::usage::Usage::default(),
                measures: crate::measure::Measures::default(),
                turns: Arc::default(),
                #[cfg(debug_assertions)]
                search_limits: RwLock::default(),
                slot: RwLock::new(StoreSlot::Starting),
                shutting_down: AtomicBool::new(false),
                worker_wake: tokio::sync::Notify::new(),
                cursor_key: rag_search::CursorKey::generate().ok(),
                models: crate::models::Models::default(),
                #[cfg(debug_assertions)]
                test_clock: RwLock::new(None),
            }),
        }
    }

    pub fn site(&self) -> &Site {
        &self.inner.site
    }

    pub(crate) fn cursor_key(&self) -> Option<&rag_search::CursorKey> {
        self.inner.cursor_key.as_ref()
    }

    /// The embedding model the Hub holds.
    pub fn models(&self) -> &crate::models::Models {
        &self.inner.models
    }

    /// Fixes the clock used for rule effective dates, or releases it with
    /// `None`. For tests of debug builds; no route reaches it.
    #[cfg(debug_assertions)]
    pub fn set_test_clock(&self, utc: Option<&str>) {
        *self
            .inner
            .test_clock
            .write()
            .unwrap_or_else(PoisonError::into_inner) = utc.map(str::to_owned);
    }

    /// The fixed test time, if any (always `None` in release builds).
    pub(crate) fn test_clock(&self) -> Option<String> {
        #[cfg(debug_assertions)]
        {
            self.inner
                .test_clock
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }
        #[cfg(not(debug_assertions))]
        {
            None
        }
    }

    pub(crate) fn login_limiter(&self) -> &LoginLimiter {
        &self.inner.login_limiter
    }

    pub(crate) fn claim_limiter(&self) -> &LoginLimiter {
        &self.inner.claim_limiter
    }

    pub(crate) fn redeem_limiter(&self) -> &LoginLimiter {
        &self.inner.redeem_limiter
    }

    pub(crate) fn refresh_limiter(&self) -> &LoginLimiter {
        &self.inner.refresh_limiter
    }

    pub(crate) fn device_limiter(&self) -> &Limiter<String> {
        &self.inner.device_limiter
    }

    pub(crate) fn mcp_limiter(&self) -> &Limiter<String> {
        &self.inner.mcp_limiter
    }

    /// Turns MCP over HTTPS on. Set once, before the Hub listens.
    pub fn set_oauth(&self, oauth: Arc<OAuth>) {
        let _ = self.inner.oauth.set(oauth);
    }

    pub(crate) fn oauth(&self) -> Option<&Arc<OAuth>> {
        self.inner.oauth.get()
    }

    pub(crate) fn person_limiter(&self) -> &Limiter<String> {
        &self.inner.person_limiter
    }

    pub(crate) fn byte_limiter(&self) -> &Limiter<crate::usage::Reading> {
        &self.inner.byte_limiter
    }

    /// What reading cost since the Hub started.
    pub fn usage(&self) -> &crate::usage::Usage {
        &self.inner.usage
    }

    /// Where the time of reads went since the Hub started.
    pub fn measures(&self) -> &crate::measure::Measures {
        &self.inner.measures
    }

    /// Whose search runs next.
    pub(crate) fn turns(&self) -> &Arc<Turns> {
        &self.inner.turns
    }

    /// How long a search may wait and work.
    pub(crate) fn search_limits(&self) -> SearchLimits {
        #[cfg(debug_assertions)]
        return *self
            .inner
            .search_limits
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        #[cfg(not(debug_assertions))]
        SearchLimits::default()
    }

    /// Changes those limits. For tests of debug builds; no route reaches it.
    #[cfg(debug_assertions)]
    pub fn set_search_limits(&self, limits: SearchLimits) {
        *self
            .inner
            .search_limits
            .write()
            .unwrap_or_else(PoisonError::into_inner) = limits;
    }

    /// Searches running or waiting now. For tests of debug builds.
    #[cfg(debug_assertions)]
    pub fn open_searches(&self) -> usize {
        self.inner.turns.open()
    }

    /// Changes the read budgets: requests per person and minute, bytes per
    /// identity, channel, project and minute. For tests of debug builds; no
    /// route reaches it.
    #[cfg(debug_assertions)]
    pub fn set_read_budgets(&self, requests: u64, bytes: u64) {
        self.inner.person_limiter.set_budget(requests);
        self.inner.byte_limiter.set_budget(bytes);
    }

    /// Changes how many MCP messages a client may send per minute and
    /// project. For tests of debug builds; no route reaches it.
    #[cfg(debug_assertions)]
    pub fn set_message_budget(&self, messages: u64) {
        self.inner.mcp_limiter.set_budget(messages);
    }

    fn slot(&self) -> StoreSlot {
        self.inner
            .slot
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set_slot(&self, slot: StoreSlot) {
        *self
            .inner
            .slot
            .write()
            .unwrap_or_else(PoisonError::into_inner) = slot;
    }

    pub fn set_ready(&self, store: Arc<Store>) {
        self.set_slot(StoreSlot::Ready(store));
    }

    pub fn set_failed(&self) {
        self.set_slot(StoreSlot::Failed);
    }

    /// The open store, if it is ready.
    pub fn store(&self) -> Option<Arc<Store>> {
        match self.slot() {
            StoreSlot::Ready(store) => Some(store),
            _ => None,
        }
    }

    /// Marks the store closed and hands it back for shutdown.
    pub fn take_store(&self) -> Option<Arc<Store>> {
        let mut slot = self
            .inner
            .slot
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        match std::mem::replace(&mut *slot, StoreSlot::Closed) {
            StoreSlot::Ready(store) => Some(store),
            _ => None,
        }
    }

    pub fn begin_shutdown(&self) {
        self.inner.shutting_down.store(true, Ordering::Release);
    }

    /// Signals the publish worker that a job is waiting (never lost: a
    /// signal sent while it works is kept for its next wait).
    pub(crate) fn wake_worker(&self) {
        self.inner.worker_wake.notify_one();
    }

    pub(crate) fn worker_wake(&self) -> &tokio::sync::Notify {
        &self.inner.worker_wake
    }

    pub fn is_shutting_down(&self) -> bool {
        self.inner.shutting_down.load(Ordering::Acquire)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct RequestId(pub(crate) String);

/// When the Hub had the headers of the request.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Arrived(pub(crate) std::time::Instant);

/// Per-request facts every handler may need. Never fails.
#[derive(Debug, Clone)]
pub(crate) struct Ctx {
    pub(crate) request_id: String,
    pub(crate) peer: Option<IpAddr>,
}

impl Ctx {
    pub(crate) fn from_parts(parts: &axum::http::request::Parts) -> Self {
        Self {
            request_id: parts
                .extensions
                .get::<RequestId>()
                .map(|id| id.0.clone())
                .unwrap_or_default(),
            peer: parts
                .extensions
                .get::<PeerAddr>()
                .map(|peer| peer.0.ip().to_canonical()),
        }
    }

    pub(crate) fn error(&self, status: StatusCode, code: &str, message: &str) -> Response {
        api_error(&self.request_id, status, code, message)
    }
}

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for Ctx {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self::from_parts(parts))
    }
}

pub(crate) fn api_error(
    request_id: &str,
    status: StatusCode,
    code: &str,
    message: &str,
) -> Response {
    (
        status,
        Json(ApiError {
            error: ErrorBody {
                code: code.to_owned(),
                message: message.to_owned(),
            },
            request_id: request_id.to_owned(),
        }),
    )
        .into_response()
}

/// Builds the Hub router. `web_dir` is the built React app (`dist`); when it
/// is absent the API still works and `/` explains the UI is not installed.
pub fn router(state: AppState, web_dir: Option<&Path>) -> Router {
    let app = Router::new()
        .route(HEALTH_PATH, get(health))
        .route(READY_PATH, get(ready))
        .route(VERSION_PATH, get(version))
        .merge(crate::routes::api_routes(state.clone()))
        .merge(crate::mcp_routes::mcp_routes(state.clone()))
        .route(api::API_PREFIX, any(api_not_found))
        .route("/api/{*rest}", any(api_not_found));

    let app = match web_dir {
        Some(dir) => {
            let serve = ServeDir::new(dir).append_index_html_on_directories(true);
            app.fallback(move |request: Request| static_file(serve.clone(), request))
        }
        None => app.fallback(no_web_ui),
    };
    app.layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            common_headers,
        ))
        .with_state(state)
}

async fn health() -> Json<Health> {
    Json(Health {
        status: api::STATUS_OK.to_owned(),
    })
}

fn not_ready(reason: &str) -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(Readiness {
            status: api::STATUS_NOT_READY.to_owned(),
            reason: Some(reason.to_owned()),
        }),
    )
        .into_response()
}

async fn ready(State(state): State<AppState>) -> Response {
    if state.is_shutting_down() {
        return not_ready(readiness_reason::SHUTTING_DOWN);
    }
    let store = match state.slot() {
        StoreSlot::Starting => return not_ready(readiness_reason::DB_STARTING),
        StoreSlot::Failed | StoreSlot::Closed => {
            return not_ready(readiness_reason::DB_UNAVAILABLE);
        }
        StoreSlot::Ready(store) => store,
    };
    match tokio::task::spawn_blocking(move || store.check_ready()).await {
        Ok(Ok(())) => Json(Readiness {
            status: api::STATUS_READY.to_owned(),
            reason: None,
        })
        .into_response(),
        Ok(Err(error)) => {
            tracing::warn!(%error, "readiness check failed");
            not_ready(readiness_reason::DB_UNAVAILABLE)
        }
        Err(_) => not_ready(readiness_reason::DB_UNAVAILABLE),
    }
}

async fn version(State(state): State<AppState>) -> Json<BuildInfo> {
    Json(state.inner.build.clone())
}

fn error_response(status: StatusCode, code: &str, message: &str, request: &Request) -> Response {
    let request_id = request
        .extensions()
        .get::<RequestId>()
        .map(|id| id.0.clone())
        .unwrap_or_default();
    api_error(&request_id, status, code, message)
}

async fn api_not_found(request: Request) -> Response {
    error_response(
        StatusCode::NOT_FOUND,
        error_code::NOT_FOUND,
        "no such endpoint",
        &request,
    )
}

async fn no_web_ui(request: Request) -> Response {
    if request.uri().path() == "/" {
        error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            error_code::WEB_UI_UNAVAILABLE,
            "the web interface is not installed on this Hub",
            &request,
        )
    } else {
        error_response(
            StatusCode::NOT_FOUND,
            error_code::NOT_FOUND,
            "not found",
            &request,
        )
    }
}

/// Serves files of the built Web app. Only GET and HEAD; anything missing
/// is a plain 404 (no SPA fallback, so unknown paths such as `/chat` are
/// never answered with the app shell).
async fn static_file(serve: ServeDir, request: Request) -> Response {
    if request.method() != Method::GET && request.method() != Method::HEAD {
        return error_response(
            StatusCode::NOT_FOUND,
            error_code::NOT_FOUND,
            "not found",
            &request,
        );
    }
    let not_found = error_response(
        StatusCode::NOT_FOUND,
        error_code::NOT_FOUND,
        "not found",
        &request,
    );
    match serve.oneshot(request).await {
        Ok(response) if response.status() == StatusCode::NOT_FOUND => not_found,
        Ok(response) => response.map(axum::body::Body::new),
        Err(infallible) => match infallible {},
    }
}

const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; font-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

/// The `Host` the client addressed: the header, or the URI authority of an
/// absolute-form request line.
fn requested_host(request: &Request) -> Option<String> {
    request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
        .or_else(|| {
            request
                .uri()
                .authority()
                .map(|authority| authority.as_str().to_owned())
        })
}

/// Runs first for every request: assigns the request ID, refuses requests
/// addressed to a name the Hub does not serve (DNS rebinding, wrong
/// virtual host), then sets the security headers. No CORS header is ever
/// set: the Web app is same-origin only.
async fn common_headers(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    let request_id = uuid::Uuid::new_v4().to_string();
    request
        .extensions_mut()
        .insert(Arrived(std::time::Instant::now()));
    request
        .extensions_mut()
        .insert(RequestId(request_id.clone()));
    let path = request.uri().path().to_owned();

    let host_ok = requested_host(&request).is_some_and(|host| state.site().host_allowed(&host));
    let mut response = if host_ok {
        next.run(request).await
    } else {
        api_error(
            &request_id,
            StatusCode::MISDIRECTED_REQUEST,
            error_code::INVALID_HOST,
            "this Hub does not answer for the requested host",
        )
    };
    let headers = response.headers_mut();
    if state.site().profile() == Profile::Lan {
        headers.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000"),
        );
    }
    if let Ok(value) = HeaderValue::from_str(&request_id) {
        headers.insert(HeaderName::from_static("x-request-id"), value);
    }
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    let dynamic = path.starts_with(api::API_PREFIX)
        || path.starts_with("/mcp/")
        || path.starts_with("/.well-known/")
        || path == HEALTH_PATH
        || path == READY_PATH
        || path == "/"
        || path.ends_with(".html");
    if dynamic {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}
