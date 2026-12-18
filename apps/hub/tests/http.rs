//! Router and runtime tests (in process, loopback only).

mod common;

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use rag_core::api::{self, REGISTERED_ROUTES};
use rag_hub::runtime::NetProfile;
use rag_hub::server::{AppState, router};
use rag_hub::site::Site;
use rag_hub::{Hub, HubConfig, HubError, build_info};

/// Port the in-process router believes it serves; requests name it in `Host`.
const TEST_PORT: u16 = 8640;
use rag_store::rusqlite::params;
use rag_store::{DataRootLock, Store};
use tower::ServiceExt;

async fn call(
    app: &axum::Router,
    method: Method,
    path: &str,
) -> (StatusCode, axum::http::HeaderMap, String) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header(header::HOST, format!("127.0.0.1:{TEST_PORT}"))
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("infallible");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    (
        status,
        headers,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

fn ready_state(dir: &std::path::Path) -> (AppState, Arc<Store>, DataRootLock) {
    let root = common::data_root(dir);
    let lock = DataRootLock::acquire(&root).expect("lock");
    let store = Arc::new(Store::open(&root, &lock).expect("store"));
    let state = AppState::new(build_info(), Site::dev(TEST_PORT));
    state.set_ready(Arc::clone(&store));
    (state, store, lock)
}

fn web_dir(dir: &std::path::Path) -> std::path::PathBuf {
    let web = dir.join("web");
    std::fs::create_dir_all(web.join("assets")).expect("web dir");
    std::fs::write(
        web.join("index.html"),
        "<!doctype html><div id=\"root\">web-shell-marker</div>",
    )
    .expect("index");
    std::fs::write(web.join("assets").join("app.js"), "console.log('app');").expect("asset");
    web
}

#[tokio::test]
async fn health_is_status_only_and_leaks_no_configuration() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (state, _store, _lock) = ready_state(dir.path());
    let app = router(state, None);
    let (status, headers, body) = call(&app, Method::GET, api::HEALTH_PATH).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, r#"{"status":"ok"}"#);
    let data_root = dir.path().to_string_lossy().to_lowercase();
    for leak in [
        data_root.as_str(),
        "data_root",
        "sqlite",
        "127.0.0.1",
        "programdata",
        "version",
    ] {
        assert!(!body.to_lowercase().contains(leak), "health leaks {leak}");
    }
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert!(headers.contains_key("x-request-id"));
}

#[tokio::test]
async fn readiness_fails_while_database_is_starting() {
    let app = router(AppState::new(build_info(), Site::dev(TEST_PORT)), None);
    let (status, _, body) = call(&app, Method::GET, api::READY_PATH).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body, r#"{"status":"not_ready","reason":"db_starting"}"#);
}

#[tokio::test]
async fn readiness_fails_when_database_failed_to_open() {
    let state = AppState::new(build_info(), Site::dev(TEST_PORT));
    state.set_failed();
    let app = router(state, None);
    let (status, _, body) = call(&app, Method::GET, api::READY_PATH).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(body.contains("db_unavailable"), "{body}");
}

#[tokio::test]
async fn readiness_follows_the_store() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (state, store, _lock) = ready_state(dir.path());
    let app = router(state.clone(), None);
    let (status, _, body) = call(&app, Method::GET, api::READY_PATH).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, r#"{"status":"ready"}"#);

    // The database goes away underneath: readiness must turn red.
    store.shutdown(Duration::from_secs(5)).expect("shutdown");
    let (status, _, body) = call(&app, Method::GET, api::READY_PATH).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(body.contains("db_unavailable"), "{body}");

    state.begin_shutdown();
    let (_, _, body) = call(&app, Method::GET, api::READY_PATH).await;
    assert!(body.contains("shutting_down"), "{body}");
}

#[tokio::test]
async fn version_endpoint_reports_the_real_build() {
    let app = router(AppState::new(build_info(), Site::dev(TEST_PORT)), None);
    let (status, _, body) = call(&app, Method::GET, api::VERSION_PATH).await;
    assert_eq!(status, StatusCode::OK);
    let json: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(json["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(json["product"], "RAG Studio Hub");
    assert_eq!(json["api_version"], "v1");
}

#[tokio::test]
async fn every_registered_route_answers() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (state, _store, _lock) = ready_state(dir.path());
    let app = router(state, None);
    for route in REGISTERED_ROUTES {
        let (status, _, _) = call(&app, Method::GET, route).await;
        assert_ne!(
            status,
            StatusCode::NOT_FOUND,
            "{route} is listed but not routed"
        );
    }
}

#[tokio::test]
async fn chat_and_ask_routes_do_not_exist() {
    let dir = tempfile::tempdir().expect("tempdir");
    let web = web_dir(dir.path());
    for app in [
        router(AppState::new(build_info(), Site::dev(TEST_PORT)), None),
        router(
            AppState::new(build_info(), Site::dev(TEST_PORT)),
            Some(&web),
        ),
    ] {
        for path in [
            "/ask",
            "/chat",
            "/Chat",
            "/api/ask",
            "/api/v1/ask",
            "/api/v1/chat",
            "/api/v1/projects/p1/ask",
            "/chat/stream",
        ] {
            for method in [Method::GET, Method::POST] {
                let (status, _, body) = call(&app, method.clone(), path).await;
                assert_eq!(
                    status,
                    StatusCode::NOT_FOUND,
                    "{method} {path} answered: {body}"
                );
                assert!(
                    !body.contains("web-shell-marker"),
                    "{path} must not return the app shell"
                );
            }
        }
    }
}

#[tokio::test]
async fn unknown_api_path_is_a_json_404_with_request_id() {
    let app = router(AppState::new(build_info(), Site::dev(TEST_PORT)), None);
    let (status, headers, body) = call(&app, Method::GET, "/api/v1/nothing-here").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let json: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(json["error"]["code"], "not_found");
    let request_id = json["request_id"].as_str().expect("request id");
    assert_eq!(headers["x-request-id"], request_id);
}

#[tokio::test]
async fn built_web_app_is_served_without_vite() {
    let dir = tempfile::tempdir().expect("tempdir");
    let web = web_dir(dir.path());
    let app = router(
        AppState::new(build_info(), Site::dev(TEST_PORT)),
        Some(&web),
    );

    let (status, headers, body) = call(&app, Method::GET, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("web-shell-marker"));
    assert!(
        headers[header::CONTENT_TYPE]
            .to_str()
            .expect("ct")
            .starts_with("text/html")
    );
    assert!(
        headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .expect("csp")
            .contains("default-src 'self'")
    );
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");

    let (status, _, body) = call(&app, Method::GET, "/assets/app.js").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("console.log"));

    let (status, _, _) = call(&app, Method::GET, "/assets/missing.js").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = call(&app, Method::GET, "/../Cargo.toml").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = call(&app, Method::POST, "/").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn root_explains_when_web_ui_is_not_installed() {
    let app = router(AppState::new(build_info(), Site::dev(TEST_PORT)), None);
    let (status, _, body) = call(&app, Method::GET, "/").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(body.contains("web_ui_unavailable"));
}

fn config(dir: &std::path::Path, bind: &str) -> HubConfig {
    HubConfig {
        data_root: common::data_root(dir),
        bind: bind.parse().expect("bind"),
        web_dir: None,
        net: NetProfile::Dev,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn non_loopback_bind_is_refused_before_touching_the_data_root() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cfg = config(dir.path(), "0.0.0.0:0");
    let root = cfg.data_root.path().to_path_buf();
    let error = Hub::start(cfg).await.err().expect("must refuse");
    assert!(matches!(error, HubError::Bind(_)), "{error:?}");
    assert_eq!(error.exit_code(), 4);
    assert!(
        !root.exists(),
        "nothing is created for a refused configuration"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn web_dir_without_index_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut cfg = config(dir.path(), "127.0.0.1:0");
    cfg.web_dir = Some(dir.path().join("empty"));
    let error = Hub::start(cfg).await.err().expect("must refuse");
    assert!(matches!(error, HubError::WebDirInvalid(_)), "{error:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn second_hub_on_the_same_data_root_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let first = Hub::start(config(dir.path(), "127.0.0.1:0"))
        .await
        .expect("first");
    let addr = first.local_addr();
    let (status, _) = tokio::task::spawn_blocking(move || common::wait_until_settled(addr))
        .await
        .expect("join");
    assert_eq!(status, 200);

    let second = Hub::start(config(dir.path(), "127.0.0.1:0"))
        .await
        .err()
        .expect("second must fail");
    assert!(matches!(second, HubError::DataRootLocked), "{second:?}");
    assert_eq!(second.exit_code(), 3);
    // The first Hub is unaffected.
    let (status, _) = tokio::task::spawn_blocking(move || common::get(addr, "/readyz"))
        .await
        .expect("join");
    assert_eq!(status, 200);

    first.shutdown().await.expect("clean stop");
    let third = Hub::start(config(dir.path(), "127.0.0.1:0"))
        .await
        .expect("free after stop");
    third.shutdown().await.expect("clean stop");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn corrupt_database_keeps_readiness_red_but_health_green() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cfg = config(dir.path(), "127.0.0.1:0");
    std::fs::create_dir_all(cfg.data_root.db_dir()).expect("db dir");
    std::fs::write(
        cfg.data_root.db_file(),
        b"this is not a sqlite database at all, just bytes".repeat(200),
    )
    .expect("garbage");
    let hub = Hub::start(cfg).await.expect("starts and reports");
    let addr = hub.local_addr();
    let (status, body) = tokio::task::spawn_blocking(move || common::wait_until_settled(addr))
        .await
        .expect("join");
    assert_eq!(status, 503);
    assert!(body.contains("db_unavailable"), "{body}");
    let (status, body) = tokio::task::spawn_blocking(move || common::get(addr, "/healthz"))
        .await
        .expect("join");
    assert_eq!((status, body.as_str()), (200, r#"{"status":"ok"}"#));
    hub.shutdown().await.expect("stop");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stop_during_a_write_job_finishes_it_then_releases_the_data_root() {
    let dir = tempfile::tempdir().expect("tempdir");
    let hub = Hub::start(config(dir.path(), "127.0.0.1:0"))
        .await
        .expect("start");
    let addr = hub.local_addr();
    let (status, _) = tokio::task::spawn_blocking(move || common::wait_until_settled(addr))
        .await
        .expect("join");
    assert_eq!(status, 200);

    let store = hub.state().store().expect("store ready");
    let job = tokio::task::spawn_blocking(move || {
        store.write(|tx| {
            for i in 0..40 {
                tx.execute(
                    "INSERT INTO audit (at_utc, actor_kind, action, result) VALUES ('2026-12-18T00:00:00Z', 'system', ?1, 'ok')",
                    params![format!("job-{i}")],
                )?;
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(())
        })
    });
    tokio::time::sleep(Duration::from_millis(80)).await;
    hub.shutdown().await.expect("clean stop while job runs");
    job.await
        .expect("join")
        .expect("job committed before the writer stopped");

    // Restart on the same data root: exactly one writer, job fully present.
    let again = Hub::start(config(dir.path(), "127.0.0.1:0"))
        .await
        .expect("restart");
    let addr = again.local_addr();
    let (status, _) = tokio::task::spawn_blocking(move || common::wait_until_settled(addr))
        .await
        .expect("join");
    assert_eq!(status, 200);
    let store = again.state().store().expect("store");
    let (count, integrity) = tokio::task::spawn_blocking(move || {
        let count: i64 = store
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM audit WHERE action LIKE 'job-%'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("count");
        (count, store.integrity_check().is_ok())
    })
    .await
    .expect("join");
    assert_eq!(count, 40);
    assert!(integrity);
    again.shutdown().await.expect("stop");
}
