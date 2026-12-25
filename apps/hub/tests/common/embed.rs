//! A Hub with a deterministic embedder (no model files), a small team and
//! two projects, for tests about document vectors and what reuses them.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rag_core::data_root::DataRoot;
use rag_hub::runtime::NetProfile;
use rag_hub::{Hub, HubConfig, RunningHub};
use rag_models::engine::{Embedded, ProbeReport};
use rag_models::manifest::{MODEL_FILES, MODEL_SCHEMA, RUNTIME_FILE, RUNTIME_SCHEMA, sha256_hex};
use rag_models::registry::{self, Preview};
use rag_models::{Embedder, ModelError, ModelManifest, RuntimeManifest};
use rag_store::{DataRootLock, Store, StoreError};
use serde_json::{Value, json};

use crate::common::{self, Browser};

pub const PASSWORD: &str = "lab only passphrase 0001";

// --------------------------------------------------------------- fakes ----

/// A model row whose files are not on disk (the Hub's own load fails); the
/// test installs a [`Fake`] with the same id and fingerprint instead.
pub fn fake_preview(name: &str, dimensions: usize) -> Preview {
    let model = ModelManifest {
        schema: MODEL_SCHEMA.to_owned(),
        name: name.to_owned(),
        source: "test".to_owned(),
        revision: "0".to_owned(),
        license: "MIT".to_owned(),
        dimensions,
        max_tokens: 512,
        pooling: "mean".to_owned(),
        normalize: true,
        query_prefix: "query: ".to_owned(),
        passage_prefix: "passage: ".to_owned(),
        files: MODEL_FILES
            .iter()
            .map(|file| ((*file).to_owned(), sha256_hex(name.as_bytes())))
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
            dimensions,
            related: 0.9,
            unrelated: 0.1,
        },
    }
}

/// Deterministic vectors from the SHA-256 of the input; records every
/// input it is asked to embed. Optionally holds inside `embed_inputs`
/// until the test lets it go.
pub struct Fake {
    id: String,
    fingerprint: String,
    dims: usize,
    seen: Mutex<Vec<String>>,
    hold: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
    /// Every call fails while set (the model "breaks").
    fail: AtomicBool,
}

impl Fake {
    pub fn new(preview: &Preview) -> Arc<Self> {
        Arc::new(Self {
            id: preview.id.clone(),
            fingerprint: preview.fingerprint.clone(),
            dims: preview.model.dimensions,
            seen: Mutex::new(Vec::new()),
            hold: Mutex::new(None),
            fail: AtomicBool::new(false),
        })
    }

    pub fn fail(&self, on: bool) {
        self.fail.store(on, Ordering::SeqCst);
    }

    pub fn seen(&self) -> Vec<String> {
        self.seen.lock().expect("seen").clone()
    }

    /// The next `embed_inputs` signals `entered` and waits for `release`.
    pub fn hold(&self) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        *self.hold.lock().expect("hold") = Some((entered_tx, release_rx));
        (entered_rx, release_tx)
    }
}

impl Embedder for Fake {
    fn model_id(&self) -> &str {
        &self.id
    }
    fn fingerprint(&self) -> &str {
        &self.fingerprint
    }
    fn dimensions(&self) -> usize {
        self.dims
    }
    fn passage_input(&self, text: &str) -> String {
        format!("passage: {text}")
    }
    fn query_input(&self, text: &str) -> String {
        format!("query: {text}")
    }
    fn embed_inputs(&self, inputs: &[String]) -> Result<Vec<Embedded>, ModelError> {
        let held = self.hold.lock().expect("hold").take();
        if let Some((entered, release)) = held {
            let _ = entered.send(());
            let _ = release.recv_timeout(Duration::from_secs(20));
        }
        if self.fail.load(Ordering::SeqCst) {
            return Err(ModelError::Inference("fake model is out".to_owned()));
        }
        self.seen
            .lock()
            .expect("seen")
            .extend(inputs.iter().cloned());
        Ok(inputs
            .iter()
            .map(|input| {
                let digest = sha256_hex(input.as_bytes());
                let raw: Vec<f32> = digest
                    .as_bytes()
                    .chunks(2)
                    .take(self.dims)
                    .map(|pair| f32::from(pair[0]) - 80.0 + f32::from(pair[1]) / 100.0)
                    .collect();
                let norm = raw.iter().map(|x| x * x).sum::<f32>().sqrt();
                Embedded {
                    vector: raw.iter().map(|x| x / norm).collect(),
                    tokens: input.split_whitespace().count(),
                    truncated: false,
                }
            })
            .collect())
    }
}

// ----------------------------------------------------------------- lab ----

pub struct Lab {
    _dir: tempfile::TempDir,
    pub root: DataRoot,
    pub rt: tokio::runtime::Runtime,
    pub hub: Option<RunningHub>,
    pub addr: SocketAddr,
}

impl Drop for Lab {
    fn drop(&mut self) {
        if let Some(hub) = self.hub.take() {
            let _ = self.rt.block_on(hub.shutdown());
        }
    }
}

pub fn start(rt: &tokio::runtime::Runtime, root: &DataRoot) -> RunningHub {
    let config = HubConfig {
        data_root: root.clone(),
        bind: "127.0.0.1:0".parse().expect("bind"),
        web_dir: None,
        net: NetProfile::Dev,
    };
    let hub = rt.block_on(Hub::start(config)).expect("hub");
    let started = Instant::now();
    while common::get(hub.local_addr(), "/readyz").0 != 200 {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "hub never became ready"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    hub
}

impl Lab {
    /// A Hub whose active model is `active` (files absent: the Hub's own
    /// load fails and the test installs a fake).
    pub fn new(active: &Preview) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = common::data_root(dir.path());
        rag_hub::admin::create_operator(&root, "operator", "Operator", PASSWORD).expect("operator");
        {
            let lock = DataRootLock::acquire(&root).expect("lock");
            let store = Store::open(&root, &lock).expect("store");
            let preview = active.clone();
            registry::change(&store, move |tx| {
                registry::record_import(tx, &preview, None)?;
                registry::publish(tx, &preview.id, None)?;
                Ok(())
            })
            .expect("model");
            store.shutdown(Duration::from_secs(10)).expect("shutdown");
        }
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("runtime");
        let hub = start(&rt, &root);
        let addr = hub.local_addr();
        Self {
            _dir: dir,
            root,
            rt,
            hub: Some(hub),
            addr,
        }
    }

    pub fn restart(&mut self) {
        if let Some(hub) = self.hub.take() {
            self.rt.block_on(hub.shutdown()).expect("shutdown");
        }
        let hub = start(&self.rt, &self.root);
        self.addr = hub.local_addr();
        self.hub = Some(hub);
    }

    pub fn state(&self) -> &rag_hub::server::AppState {
        self.hub.as_ref().expect("hub").state()
    }

    pub fn store(&self) -> Arc<Store> {
        self.state().store().expect("store")
    }

    /// Waits for the Hub's own load of the active model to fail (no files).
    pub fn wait_failed(&self) {
        let started = Instant::now();
        while !matches!(
            self.state().models().slot(),
            rag_hub::models::ModelSlot::Failed { .. }
        ) {
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "model load never settled"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Waits for the Hub's own load of the active model to fail (no files),
    /// then installs `fake`.
    pub fn install(&self, fake: &Arc<Fake>) {
        let started = Instant::now();
        while !matches!(
            self.state().models().slot(),
            rag_hub::models::ModelSlot::Failed { .. }
        ) {
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "model load never settled"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        self.state()
            .models()
            .install(Arc::clone(fake) as Arc<dyn Embedder>, None);
    }

    pub fn signed_in(&self, login: &str) -> Browser<'static> {
        let mut browser = Browser::dev(self.addr);
        let reply = browser.login(login, PASSWORD);
        assert_eq!(reply.status, 200, "login {login}: {}", reply.body);
        browser
    }

    pub fn count(&self, sql: &'static str, arg: String) -> i64 {
        self.store()
            .read(move |conn| Ok(conn.query_row(sql, [arg], |row| row.get(0))?))
            .expect("count")
    }

    pub fn sql(
        &self,
        f: impl FnOnce(&rag_store::rusqlite::Transaction<'_>) -> rag_store::rusqlite::Result<()>
        + Send
        + 'static,
    ) {
        self.store()
            .write(move |tx| f(tx).map_err(StoreError::from))
            .expect("sql");
    }
}

/// Waits until no chunk of an active snapshot lacks a vector, then a
/// little longer so a pass started meanwhile is seen.
pub fn settle(op: &Browser<'_>) -> Value {
    let started = Instant::now();
    loop {
        let reply = op.request("GET", "/api/v1/admin/models", None);
        assert_eq!(reply.status, 200, "{}", reply.body);
        let body = reply.json();
        if body["embedding"]["pending"] == 0 {
            std::thread::sleep(Duration::from_millis(300));
            let again = op.request("GET", "/api/v1/admin/models", None).json();
            if again["embedding"]["pending"] == 0 {
                return again;
            }
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "embedding never settled: {body}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

// ----------------------------------------------------------- documents ----

pub struct Team {
    pub op: Browser<'static>,
    pub admin: Browser<'static>,
    pub editor: Browser<'static>,
    pub p1: String,
    pub p2: String,
}

pub fn team(lab: &Lab) -> Team {
    let op = lab.signed_in("operator");
    let mut ids = BTreeMap::new();
    for login in ["admin1", "editora"] {
        let body = json!({ "login": login, "display_name": login, "password": PASSWORD });
        let reply = op.request("POST", "/api/v1/users", Some(&body.to_string()));
        assert_eq!(reply.status, 201, "{}", reply.body);
        ids.insert(
            login,
            reply.json()["user"]["id"].as_str().expect("id").to_owned(),
        );
    }
    let project = |name: &str| {
        let body = json!({ "name": name, "admin_user_id": ids["admin1"] }).to_string();
        let reply = op.request("POST", "/api/v1/projects", Some(&body));
        assert_eq!(reply.status, 201, "{}", reply.body);
        reply.json()["project"]["id"]
            .as_str()
            .expect("id")
            .to_owned()
    };
    let (p1, p2) = (project("Payments"), project("Logistics"));
    let admin = lab.signed_in("admin1");
    for project in [&p1, &p2] {
        let body = json!({ "login": "editora", "role": "editor" }).to_string();
        let reply = admin.request(
            "POST",
            &format!("/api/v1/projects/{project}/members"),
            Some(&body),
        );
        assert_eq!(reply.status, 201, "{}", reply.body);
    }
    Team {
        op,
        admin,
        editor: lab.signed_in("editora"),
        p1,
        p2,
    }
}

pub fn wait_job(who: &Browser<'_>, location: &str) {
    let started = Instant::now();
    loop {
        let job = who.request("GET", location, None).json()["job"].clone();
        match job["state"].as_str() {
            Some("queued" | "indexing" | "validating") => {}
            Some("published") => return,
            _ => panic!("job failed: {job}"),
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "job stuck: {job}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn publish(who: &Browser<'_>, project: &str, doc: &str, draft: &str) {
    let meta = who.request(
        "GET",
        &format!("/api/v1/projects/{project}/documents/{doc}"),
        None,
    );
    assert_eq!(meta.status, 200, "{}", meta.body);
    let etag = meta.header("etag").expect("etag").to_owned();
    let base = meta.json()["document"]["head"]["revision_id"].clone();
    let key = format!("test-{}", uuid::Uuid::new_v4());
    let body = json!({ "draft_id": draft, "base_revision_id": base }).to_string();
    let reply = who.request_with(
        "POST",
        &format!("/api/v1/projects/{project}/documents/{doc}/publish"),
        &[("If-Match", &etag), ("Idempotency-Key", &key)],
        Some(&body),
    );
    assert_eq!(reply.status, 202, "{}", reply.body);
    wait_job(who, reply.header("location").expect("location"));
}

/// Creates and publishes a document; returns its id.
pub fn create(who: &Browser<'_>, project: &str, path: &str, text: &str) -> String {
    let body = json!({ "path": path, "content": text }).to_string();
    let reply = who.request(
        "POST",
        &format!("/api/v1/projects/{project}/documents"),
        Some(&body),
    );
    assert_eq!(reply.status, 201, "{}", reply.body);
    let created = reply.json();
    let doc = created["document"]["id"].as_str().expect("id").to_owned();
    publish(
        who,
        project,
        &doc,
        created["draft"]["id"].as_str().expect("draft"),
    );
    doc
}

/// Publishes a new revision of `doc` with `text` (`None`: unchanged).
pub fn revise(who: &Browser<'_>, project: &str, doc: &str, text: Option<&str>) {
    let reply = who.request(
        "POST",
        &format!("/api/v1/projects/{project}/documents/{doc}/drafts"),
        Some("{}"),
    );
    assert_eq!(reply.status, 201, "{}", reply.body);
    let draft = reply.json()["draft"].clone();
    let id = draft["id"].as_str().expect("id").to_owned();
    if let Some(text) = text {
        let etag = format!("\"{}\"", draft["etag"].as_str().expect("etag"));
        let body = json!({ "content": text }).to_string();
        let saved = who.request_with(
            "PUT",
            &format!("/api/v1/projects/{project}/drafts/{id}"),
            &[("If-Match", &etag)],
            Some(&body),
        );
        assert_eq!(saved.status, 200, "{}", saved.body);
    }
    publish(who, project, doc, &id);
}

/// A request as the bridge sends it: no cookie, no `Origin`, the device
/// credential in `Authorization`.
pub fn device_call(
    addr: SocketAddr,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<&Value>,
) -> common::Reply {
    let auth = token.map(|token| format!("Bearer {token}"));
    let headers: Vec<(&str, &str)> = auth
        .as_deref()
        .map(|value| ("Authorization", value))
        .into_iter()
        .collect();
    let body = body.map(Value::to_string);
    common::send(
        addr,
        None,
        &addr.to_string(),
        method,
        path,
        &headers,
        body.as_deref(),
    )
    .expect("request")
}

/// Pairs a device of `person` with `project` on the internal channel (what
/// `rag-bridge pair` does for Claude Code); returns its access token.
pub fn pair(addr: SocketAddr, person: &Browser<'_>, project: &str) -> String {
    let body = json!({ "project_id": project, "channel": "internal", "device_label": "Laptop B" });
    let issued = person.request("POST", "/api/v1/pairings", Some(&body.to_string()));
    assert_eq!(issued.status, 201, "{}", issued.body);
    let pairing = issued.json()["pairing"].clone();
    let (id, code) = (
        pairing["id"].as_str().expect("id").to_owned(),
        pairing["code"].as_str().expect("code").to_owned(),
    );
    let secret = format!(
        "{:032x}{:032x}",
        uuid::Uuid::new_v4().as_u128(),
        uuid::Uuid::new_v4().as_u128()
    );
    let claim = json!({
        "code": code,
        "project_id": project,
        "device_name": "Laptop B",
        "claim_challenge": sha256_hex(secret.as_bytes()),
    });
    let claimed = device_call(addr, "POST", "/api/v1/pairings/claim", None, Some(&claim));
    assert_eq!(claimed.status, 200, "{}", claimed.body);
    let redeem = json!({ "claim_secret": secret });
    let path = format!("/api/v1/pairings/{id}/redeem");
    assert_eq!(
        device_call(addr, "POST", &path, None, Some(&redeem)).status,
        202
    );
    let confirmed = person.request(
        "POST",
        &format!("/api/v1/pairings/{id}/confirm"),
        Some(&json!({ "project_id": project }).to_string()),
    );
    assert_eq!(confirmed.status, 201, "{}", confirmed.body);
    let issued = device_call(addr, "POST", &path, None, Some(&redeem));
    assert_eq!(issued.status, 200, "{}", issued.body);
    issued.json()["access_token"]
        .as_str()
        .expect("access")
        .to_owned()
}

pub fn search(who: &Browser<'_>, project: &str, body: Value) -> common::Reply {
    who.request(
        "POST",
        &format!("/api/v1/projects/{project}/search"),
        Some(&body.to_string()),
    )
}

pub fn status(who: &Browser<'_>, project: &str) -> Value {
    let reply = who.request("GET", &format!("/api/v1/projects/{project}/status"), None);
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply.json()
}

pub fn chunk_ids(reply: &Value) -> Vec<String> {
    reply["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| hit["chunk_id"].as_str().expect("chunk").to_owned())
        .collect()
}
