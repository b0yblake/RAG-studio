//! L07-T01 over HTTP, without real model files: the Hub keeps serving when
//! the active model cannot be loaded (keyword only, error code shown to the
//! operator), only operators see or change models, a model that does not
//! load is never published, and retiring turns embeddings off.

mod common;

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use common::Browser;
use rag_core::data_root::DataRoot;
use rag_hub::runtime::NetProfile;
use rag_hub::{Hub, HubConfig, RunningHub};
use rag_models::engine::ProbeReport;
use rag_models::manifest::{MODEL_FILES, MODEL_SCHEMA, RUNTIME_FILE, RUNTIME_SCHEMA};
use rag_models::registry::{self, Preview};
use rag_models::{ModelManifest, RuntimeManifest};
use rag_store::{DataRootLock, Store};
use serde_json::{Value, json};

const PASSWORD: &str = "lab only passphrase 0001";

/// A model whose files are not on disk: every load fails with
/// `file_missing`.
fn fake_preview(name: &str) -> Preview {
    let model = ModelManifest {
        schema: MODEL_SCHEMA.to_owned(),
        name: name.to_owned(),
        source: "test".to_owned(),
        revision: "0".to_owned(),
        license: "MIT".to_owned(),
        dimensions: 384,
        max_tokens: 512,
        pooling: "mean".to_owned(),
        normalize: true,
        query_prefix: "query: ".to_owned(),
        passage_prefix: "passage: ".to_owned(),
        files: MODEL_FILES
            .iter()
            .map(|file| {
                (
                    (*file).to_owned(),
                    rag_models::manifest::sha256_hex(name.as_bytes()),
                )
            })
            .collect(),
    };
    let runtime = RuntimeManifest {
        schema: RUNTIME_SCHEMA.to_owned(),
        name: "onnxruntime".to_owned(),
        version: "1.31.0".to_owned(),
        platform: "win-x64".to_owned(),
        license: "MIT".to_owned(),
        files: BTreeMap::from([(RUNTIME_FILE.to_owned(), "0".repeat(64))]),
    };
    Preview {
        id: model.id(),
        fingerprint: model.fingerprint(),
        model,
        runtime,
        probe: ProbeReport {
            dimensions: 384,
            related: 0.9,
            unrelated: 0.8,
        },
    }
}

struct Lab {
    _dir: tempfile::TempDir,
    rt: tokio::runtime::Runtime,
    hub: Option<RunningHub>,
    addr: SocketAddr,
}

impl Drop for Lab {
    fn drop(&mut self) {
        if let Some(hub) = self.hub.take() {
            let _ = self.rt.block_on(hub.shutdown());
        }
    }
}

impl Lab {
    /// `before` runs on the store before the Hub starts.
    fn new(before: impl FnOnce(&DataRoot, &Store)) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = common::data_root(dir.path());
        rag_hub::admin::create_operator(&root, "operator", "Operator", PASSWORD).expect("operator");
        {
            let lock = DataRootLock::acquire(&root).expect("lock");
            let store = Store::open(&root, &lock).expect("store");
            before(&root, &store);
            store.shutdown(Duration::from_secs(10)).expect("shutdown");
        }
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("runtime");
        let config = HubConfig {
            data_root: root,
            bind: "127.0.0.1:0".parse().expect("bind"),
            web_dir: None,
            net: NetProfile::Dev,
        };
        let hub = rt.block_on(Hub::start(config)).expect("hub");
        let addr = hub.local_addr();
        let started = Instant::now();
        while common::get(addr, "/readyz").0 != 200 {
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "hub never became ready"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        Self {
            _dir: dir,
            rt,
            hub: Some(hub),
            addr,
        }
    }

    fn signed_in(&self, login: &str) -> Browser<'static> {
        let mut browser = Browser::dev(self.addr);
        let reply = browser.login(login, PASSWORD);
        assert_eq!(reply.status, 200, "login {login}: {}", reply.body);
        browser
    }

    fn store(&self) -> std::sync::Arc<Store> {
        self.hub
            .as_ref()
            .expect("hub")
            .state()
            .store()
            .expect("store")
    }

    fn audit(&self, action: &'static str) -> Vec<(String, Option<String>)> {
        self.store()
            .read(move |conn| {
                let mut stmt = conn
                    .prepare("SELECT result, reason FROM audit WHERE action = ?1 ORDER BY seq")?;
                let rows = stmt
                    .query_map([action], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            })
            .expect("audit")
    }
}

fn models(op: &Browser<'_>) -> Value {
    let reply = op.request("GET", "/api/v1/admin/models", None);
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply.json()
}

/// Waits until the Hub has finished looking at the active model.
fn settled(op: &Browser<'_>) -> Value {
    let started = Instant::now();
    loop {
        let body = models(op);
        if body["loaded"]["state"] != "loading" && started.elapsed() > Duration::from_millis(200) {
            return body;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "model never settled: {body}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn record(store: &Store, preview: Preview, publish: bool) -> String {
    let id = preview.id.clone();
    registry::change(store, move |tx| {
        registry::record_import(tx, &preview, None)?;
        if publish {
            registry::publish(tx, &preview.id, None)?;
        }
        Ok(())
    })
    .expect("record");
    id
}

#[test]
fn without_a_model_the_hub_serves_keywords_only() {
    let lab = Lab::new(|_, _| {});
    let op = lab.signed_in("operator");
    let body = settled(&op);
    assert_eq!(body["models"], json!([]));
    assert_eq!(body["loaded"]["state"], "off");
    assert_eq!(body["loaded"]["modes"], json!(["keyword"]));
}

#[test]
fn a_model_that_cannot_load_is_reported_never_published_and_can_be_retired() {
    let mut active_id = String::new();
    let lab = Lab::new(|_, store| {
        active_id = record(store, fake_preview("broken-active"), true);
    });
    let op = lab.signed_in("operator");

    // The Hub started anyway; the operator sees why embeddings are off.
    let body = settled(&op);
    assert_eq!(body["models"][0]["id"], active_id.as_str());
    assert_eq!(body["models"][0]["state"], "active");
    assert_eq!(body["loaded"]["state"], "failed");
    assert_eq!(body["loaded"]["model_id"], active_id.as_str());
    assert_eq!(body["loaded"]["error_code"], "file_missing");
    assert_eq!(body["loaded"]["modes"], json!(["keyword"]));

    // Only operators see or change models.
    let user_body = json!({ "login": "reader", "display_name": "Reader", "password": PASSWORD });
    let created = op.request("POST", "/api/v1/users", Some(&user_body.to_string()));
    assert_eq!(created.status, 201, "{}", created.body);
    let reader = lab.signed_in("reader");
    for (method, path) in [
        ("GET", "/api/v1/admin/models".to_owned()),
        ("POST", format!("/api/v1/admin/models/{active_id}/publish")),
        ("POST", format!("/api/v1/admin/models/{active_id}/retire")),
    ] {
        let reply = reader.request(method, &path, None);
        assert_eq!(
            (reply.status, reply.code()),
            (403, "operator_required".to_owned()),
            "{path}"
        );
    }
    let anonymous = Browser::dev(lab.addr).request("GET", "/api/v1/admin/models", None);
    assert_eq!(anonymous.status, 401);

    // A second model whose files are missing is not published.
    let other = record(&lab.store(), fake_preview("broken-other"), false);
    let reply = op.request(
        "POST",
        &format!("/api/v1/admin/models/{other}/publish"),
        None,
    );
    assert_eq!(
        (reply.status, reply.code()),
        (422, "file_missing".to_owned()),
        "{}",
        reply.body
    );
    let body = models(&op);
    let states: BTreeMap<String, String> = body["models"]
        .as_array()
        .expect("models")
        .iter()
        .map(|m| {
            (
                m["id"].as_str().unwrap_or_default().to_owned(),
                m["state"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    assert_eq!(states[&active_id], "active");
    assert_eq!(states[&other], "verified");
    assert_eq!(
        lab.audit("model.publish"),
        vec![
            ("denied".to_owned(), Some("operator_required".to_owned())),
            ("error".to_owned(), Some("file_missing".to_owned())),
        ]
    );

    let unknown = op.request("POST", "/api/v1/admin/models/mnothere/publish", None);
    assert_eq!(
        (unknown.status, unknown.code()),
        (404, "model_not_found".to_owned())
    );

    // Retiring the active model: no model, keyword only.
    let reply = op.request(
        "POST",
        &format!("/api/v1/admin/models/{active_id}/retire"),
        None,
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    let body = reply.json();
    assert_eq!(body["model"]["state"], "retired");
    assert_eq!(body["loaded"]["state"], "off");
    assert_eq!(
        lab.audit("model.retire"),
        vec![
            ("denied".to_owned(), Some("operator_required".to_owned())),
            ("ok".to_owned(), None),
        ]
    );
    let denied = lab.audit("model.list");
    assert_eq!(
        denied,
        vec![("denied".to_owned(), Some("operator_required".to_owned()))]
    );
}
