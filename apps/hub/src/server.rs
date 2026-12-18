//! HTTP router and shared state.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use axum::Router;
use axum::extract::{Request, State};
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

#[derive(Clone)]
enum StoreSlot {
    Starting,
    Ready(Arc<Store>),
    Failed,
    Closed,
}

struct Inner {
    build: BuildInfo,
    slot: RwLock<StoreSlot>,
    shutting_down: AtomicBool,
}

/// State shared by every request. Cheap to clone.
#[derive(Clone)]
pub struct AppState {
    inner: Arc<Inner>,
}

impl AppState {
    pub fn new(build: BuildInfo) -> Self {
        Self {
            inner: Arc::new(Inner {
                build,
                slot: RwLock::new(StoreSlot::Starting),
                shutting_down: AtomicBool::new(false),
            }),
        }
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

    pub fn is_shutting_down(&self) -> bool {
        self.inner.shutting_down.load(Ordering::Acquire)
    }
}

#[derive(Clone)]
struct RequestId(String);

/// Builds the Hub router. `web_dir` is the built React app (`dist`); when it
/// is absent the API still works and `/` explains the UI is not installed.
pub fn router(state: AppState, web_dir: Option<&Path>) -> Router {
    let app = Router::new()
        .route(HEALTH_PATH, get(health))
        .route(READY_PATH, get(ready))
        .route(VERSION_PATH, get(version))
        .route(api::API_PREFIX, any(api_not_found))
        .route("/api/{*rest}", any(api_not_found));

    let app = match web_dir {
        Some(dir) => {
            let serve = ServeDir::new(dir).append_index_html_on_directories(true);
            app.fallback(move |request: Request| static_file(serve.clone(), request))
        }
        None => app.fallback(no_web_ui),
    };
    app.layer(middleware::from_fn(common_headers))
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
    (
        status,
        Json(ApiError {
            error: ErrorBody {
                code: code.to_owned(),
                message: message.to_owned(),
            },
            request_id,
        }),
    )
        .into_response()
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

async fn common_headers(mut request: Request, next: Next) -> Response {
    let request_id = uuid::Uuid::new_v4().to_string();
    request
        .extensions_mut()
        .insert(RequestId(request_id.clone()));
    let path = request.uri().path().to_owned();

    let mut response = next.run(request).await;
    let headers = response.headers_mut();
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
        || path == HEALTH_PATH
        || path == READY_PATH
        || path == "/"
        || path.ends_with(".html");
    if dynamic {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}
