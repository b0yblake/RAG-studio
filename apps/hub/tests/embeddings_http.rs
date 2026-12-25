//! L07-T02 and L07-T03 over HTTP with a deterministic embedder (no model
//! files): which document changes make new vectors, reuse across restarts,
//! projects kept apart, models never mixed, a batch whose model stopped
//! being active stores nothing; hybrid search with its keyword fallback
//! while the model is out (LAN08), the same chunk ids for a Web session and
//! a device credential, and query embeddings counted apart; and reranking
//! (L07-T04) with a deterministic scorer: its order, a scorer that is
//! missing, late or out, and access lost while it runs.

mod common;

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::Browser;
use rag_core::data_root::DataRoot;
use rag_hub::runtime::NetProfile;
use rag_hub::{Hub, HubConfig, RunningHub};
use rag_models::engine::{Embedded, ProbeReport};
use rag_models::manifest::TOKENIZER_FILES;
use rag_models::manifest::{MODEL_FILES, MODEL_SCHEMA, RUNTIME_FILE, RUNTIME_SCHEMA, sha256_hex};
use rag_models::registry::{self, Preview};
use rag_models::rerank::{RERANKER_SCHEMA, Reference, RerankProbe};
use rag_models::rerank_registry::{self, RerankPreview};
use rag_models::{Embedder, ModelError, ModelManifest, RerankManifest, RuntimeManifest, Scorer};
use rag_store::{DataRootLock, Store, StoreError};
use serde_json::{Value, json};

const PASSWORD: &str = "lab only passphrase 0001";

// --------------------------------------------------------------- fakes ----

/// A model row whose files are not on disk (the Hub's own load fails); the
/// test installs a [`Fake`] with the same id and fingerprint instead.
fn fake_preview(name: &str, dimensions: usize) -> Preview {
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
struct Fake {
    id: String,
    fingerprint: String,
    dims: usize,
    seen: Mutex<Vec<String>>,
    hold: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
    /// Every call fails while set (the model "breaks").
    fail: AtomicBool,
}

impl Fake {
    fn new(preview: &Preview) -> Arc<Self> {
        Arc::new(Self {
            id: preview.id.clone(),
            fingerprint: preview.fingerprint.clone(),
            dims: preview.model.dimensions,
            seen: Mutex::new(Vec::new()),
            hold: Mutex::new(None),
            fail: AtomicBool::new(false),
        })
    }

    fn fail(&self, on: bool) {
        self.fail.store(on, Ordering::SeqCst);
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().expect("seen").clone()
    }

    /// The next `embed_inputs` signals `entered` and waits for `release`.
    fn hold(&self) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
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

struct Lab {
    _dir: tempfile::TempDir,
    root: DataRoot,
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

fn start(rt: &tokio::runtime::Runtime, root: &DataRoot) -> RunningHub {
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
    fn new(active: &Preview) -> Self {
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

    fn restart(&mut self) {
        if let Some(hub) = self.hub.take() {
            self.rt.block_on(hub.shutdown()).expect("shutdown");
        }
        let hub = start(&self.rt, &self.root);
        self.addr = hub.local_addr();
        self.hub = Some(hub);
    }

    fn state(&self) -> &rag_hub::server::AppState {
        self.hub.as_ref().expect("hub").state()
    }

    fn store(&self) -> Arc<Store> {
        self.state().store().expect("store")
    }

    /// Waits for the Hub's own load of the active model to fail (no files).
    fn wait_failed(&self) {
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
    fn install(&self, fake: &Arc<Fake>) {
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

    fn signed_in(&self, login: &str) -> Browser<'static> {
        let mut browser = Browser::dev(self.addr);
        let reply = browser.login(login, PASSWORD);
        assert_eq!(reply.status, 200, "login {login}: {}", reply.body);
        browser
    }

    fn count(&self, sql: &'static str, arg: String) -> i64 {
        self.store()
            .read(move |conn| Ok(conn.query_row(sql, [arg], |row| row.get(0))?))
            .expect("count")
    }

    fn sql(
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
fn settle(op: &Browser<'_>) -> Value {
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

struct Team {
    op: Browser<'static>,
    admin: Browser<'static>,
    editor: Browser<'static>,
    p1: String,
    p2: String,
}

fn team(lab: &Lab) -> Team {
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

fn wait_job(who: &Browser<'_>, location: &str) {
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

fn publish(who: &Browser<'_>, project: &str, doc: &str, draft: &str) {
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
fn create(who: &Browser<'_>, project: &str, path: &str, text: &str) -> String {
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
fn revise(who: &Browser<'_>, project: &str, doc: &str, text: Option<&str>) {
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

const POLICY: &str = "# Hoàn tiền\n\n## Thẻ\nHoàn tiền về thẻ trong 7 ngày làm việc kể từ khi duyệt.\n\n## Ví điện tử\nHoàn tiền về ví trong 24 giờ.\n\n# Giao hàng\n\n## Nội thành\nGiao trong ngày nếu đặt trước 11 giờ.\n";
const POLICY_RENAMED: &str = "# Hoàn tiền cho khách lẻ\n\n## Thẻ\nHoàn tiền về thẻ trong 7 ngày làm việc kể từ khi duyệt.\n\n## Ví điện tử\nHoàn tiền về ví trong 24 giờ.\n\n# Giao hàng\n\n## Nội thành\nGiao trong ngày nếu đặt trước 11 giờ.\n";
const ERRORS: &str = "# Mã lỗi\n\n## PAY-409\nGửi lại lệnh thanh toán sau 5 phút.\n";
const OTHER: &str = "# Kho\n\n## Nhập kho\nKiểm đếm hàng trước khi ký nhận.\n";

const LINKS_P: &str = "SELECT count(*) FROM chunk_embeddings WHERE project_id = ?1";
const VECTORS_P: &str = "SELECT count(*) FROM embeddings WHERE project_id = ?1";

#[test]
fn only_changed_inputs_get_new_vectors_even_after_a_restart() {
    let m1 = fake_preview("fake-one", 8);
    let mut lab = Lab::new(&m1);
    let fake = Fake::new(&m1);
    lab.install(&fake);
    let t = team(&lab);

    let policy = create(&t.editor, &t.p1, "policy/refunds.md", POLICY);
    let errors = create(&t.editor, &t.p1, "codes/errors.md", ERRORS);
    create(&t.editor, &t.p2, "ops/warehouse.md", OTHER);
    let first = settle(&t.op);
    let first_inputs = fake.seen();
    assert!(!first_inputs.is_empty());
    assert_eq!(
        first["embedding"]["document_embeddings"],
        first_inputs.len()
    );
    let p2_vectors = lab.count(VECTORS_P, t.p2.clone());
    assert!(p2_vectors > 0);
    assert_eq!(
        lab.count(LINKS_P, t.p1.clone()) + lab.count(LINKS_P, t.p2.clone()),
        lab.count("SELECT count(*) FROM chunks WHERE ?1 = ?1", String::new()),
        "every chunk has a vector"
    );

    // A new revision with the same text, and a change of channels (ACL
    // labels), make no new vector.
    revise(&t.editor, &t.p1, &errors, None);
    let channels = json!({ "channels": ["claude_cloud"] }).to_string();
    let reply = t.admin.request(
        "PUT",
        &format!("/api/v1/projects/{}/channels", t.p1),
        Some(&channels),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    let reply = t.admin.request(
        "PUT",
        &format!("/api/v1/projects/{}/documents/{policy}/channels", t.p1),
        Some(&channels),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    lab.state().models().wake();
    settle(&t.op);
    assert_eq!(fake.seen().len(), first_inputs.len(), "no new embedding");

    // Renaming a parent section changes the input of the chunks under it
    // only: the other section's chunks keep their vectors, P2 is untouched.
    revise(&t.editor, &t.p1, &policy, Some(POLICY_RENAMED));
    let after = settle(&t.op);
    let new_inputs: Vec<String> = fake.seen()[first_inputs.len()..].to_vec();
    assert!(
        !new_inputs.is_empty(),
        "the renamed section is embedded again"
    );
    for input in &new_inputs {
        assert!(
            input.contains("Hoàn tiền cho khách lẻ"),
            "only the renamed section: {input}"
        );
        assert!(
            !input.contains("Giao trong ngày"),
            "the other section is reused: {input}"
        );
        assert!(!input.contains("Kiểm đếm"), "P2 is untouched: {input}");
    }
    assert!(after["embedding"]["reused"].as_u64().expect("reused") > 0);
    assert_eq!(lab.count(VECTORS_P, t.p2.clone()), p2_vectors);

    // A restart with the same configuration embeds nothing.
    let total = fake.seen().len();
    lab.restart();
    let fake_again = Fake::new(&m1);
    lab.install(&fake_again);
    let op = lab.signed_in("operator");
    lab.state().models().wake();
    let body = settle(&op);
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        fake_again.seen().is_empty(),
        "restart embedded {:?}",
        fake_again.seen()
    );
    assert_eq!(body["embedding"]["batches"], 0);
    assert_eq!(fake.seen().len(), total);
}

#[test]
fn models_never_mix_and_a_batch_of_a_retired_model_stores_nothing() {
    let m1 = fake_preview("fake-one", 8);
    let lab = Lab::new(&m1);
    let fake1 = Fake::new(&m1);
    lab.install(&fake1);
    let t = team(&lab);
    create(&t.editor, &t.p1, "policy/refunds.md", POLICY);
    settle(&t.op);
    let m1_links = lab.count(
        "SELECT count(*) FROM chunk_embeddings WHERE model_id = ?1",
        m1.id.clone(),
    );
    assert!(m1_links > 0);

    // A second model: every chunk gets its own vector under it; nothing of
    // the first model is reused or overwritten.
    let m2 = fake_preview("fake-two", 6);
    let preview = m2.clone();
    lab.sql(move |tx| {
        registry::record_import(tx, &preview, None)
            .map_err(|_| rag_store::rusqlite::Error::InvalidQuery)?;
        registry::publish(tx, &preview.id, None)
            .map_err(|_| rag_store::rusqlite::Error::InvalidQuery)?;
        Ok(())
    });
    let fake2 = Fake::new(&m2);
    lab.state()
        .models()
        .install(Arc::clone(&fake2) as Arc<dyn Embedder>, None);
    settle(&t.op);
    assert_eq!(
        lab.count(
            "SELECT count(*) FROM chunk_embeddings WHERE model_id = ?1",
            m2.id.clone()
        ),
        m1_links
    );
    assert_eq!(
        lab.count(
            "SELECT count(*) FROM chunk_embeddings WHERE model_id = ?1",
            m1.id.clone()
        ),
        m1_links
    );
    assert_eq!(
        lab.count(
            "SELECT count(*) FROM embeddings WHERE model_id = ?1 AND dims <> 6",
            m2.id.clone()
        ),
        0
    );
    assert_eq!(
        lab.count(
            "SELECT count(*) FROM embeddings WHERE model_id = ?1 AND dims <> 8",
            m1.id.clone()
        ),
        0
    );
    assert_eq!(
        fake2.seen().len(),
        fake1.seen().len(),
        "the second model embeds every input itself"
    );

    // The model is retired while a batch is being embedded: the batch is
    // dropped and nothing is stored for it.
    let (entered, release) = fake2.hold();
    let doc = create(&t.editor, &t.p1, "codes/errors.md", ERRORS);
    entered
        .recv_timeout(Duration::from_secs(20))
        .expect("batch started");
    let id = m2.id.clone();
    lab.sql(move |tx| {
        tx.execute(
            "UPDATE embedding_models SET state = 'retired' WHERE id = ?1",
            [id],
        )?;
        Ok(())
    });
    release.send(()).expect("release");
    let started = Instant::now();
    while lab
        .state()
        .models()
        .stats()
        .dropped
        .load(std::sync::atomic::Ordering::Relaxed)
        == 0
    {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "batch never dropped"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let pay = lab.count(
        "SELECT count(*) FROM chunk_embeddings ce JOIN chunks c ON c.pk = ce.chunk_pk WHERE c.source_text LIKE '%' || ?1 || '%'",
        "PAY-409".to_owned(),
    );
    assert_eq!(pay, 0, "nothing stored for {doc}");
}

// ------------------------------------------------------------- hybrid ----

/// A request as the bridge sends it: no cookie, no `Origin`, the device
/// credential in `Authorization`.
fn device_call(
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
fn pair(addr: SocketAddr, person: &Browser<'_>, project: &str) -> String {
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

fn search(who: &Browser<'_>, project: &str, body: Value) -> common::Reply {
    who.request(
        "POST",
        &format!("/api/v1/projects/{project}/search"),
        Some(&body.to_string()),
    )
}

fn status(who: &Browser<'_>, project: &str) -> Value {
    let reply = who.request("GET", &format!("/api/v1/projects/{project}/status"), None);
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply.json()
}

fn chunk_ids(reply: &Value) -> Vec<String> {
    reply["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| hit["chunk_id"].as_str().expect("chunk").to_owned())
        .collect()
}

fn counter(
    lab: &Lab,
    pick: fn(&rag_hub::models::EmbedStats) -> &std::sync::atomic::AtomicU64,
) -> u64 {
    pick(lab.state().models().stats()).load(Ordering::Relaxed)
}

#[test]
fn hybrid_falls_back_to_keywords_while_the_model_is_out_and_web_and_device_get_the_same_ids() {
    let m1 = fake_preview("fake-one", 8);
    let lab = Lab::new(&m1);
    // The published model cannot be loaded (its files are absent).
    lab.wait_failed();
    let t = team(&lab);
    let policy = create(&t.editor, &t.p1, "policy/refunds.md", POLICY);
    let reply = search(&t.editor, &t.p1, json!({ "query": "hoàn tiền thẻ" }));
    assert_eq!(reply.status, 200, "{}", reply.body);
    let body = reply.json();
    assert_eq!(body["mode_used"], "keyword");
    assert_eq!(body["warnings"], json!(["model_unavailable"]));
    assert!(!chunk_ids(&body).is_empty());
    let hybrid = search(
        &t.editor,
        &t.p1,
        json!({ "query": "hoàn tiền thẻ", "mode": "hybrid" }),
    );
    assert_eq!(
        (hybrid.status, hybrid.code()),
        (503, "hybrid_unavailable".to_owned())
    );
    let st = status(&t.editor, &t.p1);
    assert_eq!(st["modes"], json!(["keyword"]));
    assert_eq!(st["warnings"], json!(["model_unavailable"]));
    assert_eq!(st["embedding"], Value::Null);

    // The model is back: every chunk gets its vector, searches run hybrid.
    let fake = Fake::new(&m1);
    lab.install(&fake);
    // Hashed vectors are unrelated to meaning: let every chunk through.
    lab.state().models().set_min_similarity(-1.0);
    let settled = settle(&t.op);
    let documents = settled["embedding"]["document_embeddings"].clone();
    let st = status(&t.editor, &t.p1);
    assert_eq!(st["modes"], json!(["keyword", "hybrid"]));
    assert_eq!(st["embedding"], json!(m1.id));
    assert_eq!(st["warnings"], json!([]));
    let web = search(
        &t.editor,
        &t.p1,
        json!({ "query": "hoàn tiền thẻ", "k": 5 }),
    )
    .json();
    assert_eq!(web["mode_used"], "hybrid");
    assert_eq!(web["warnings"], json!([]));

    // Claude Code reaches the Hub through the bridge with a device
    // credential: same person, project, mode and snapshot, same chunk ids.
    let token = pair(lab.addr, &t.editor, &t.p1);
    let device = device_call(
        lab.addr,
        "POST",
        &format!("/api/v1/projects/{}/search", t.p1),
        Some(&token),
        Some(&json!({ "query": "hoàn tiền thẻ", "k": 5 })),
    );
    assert_eq!(device.status, 200, "{}", device.body);
    let device = device.json();
    assert_eq!(device["mode_used"], "hybrid");
    assert_eq!(device["snapshot"], web["snapshot"]);
    assert_eq!(chunk_ids(&device), chunk_ids(&web));
    let device_status = device_call(
        lab.addr,
        "GET",
        &format!("/api/v1/projects/{}/status", t.p1),
        Some(&token),
        None,
    )
    .json();
    assert_eq!(device_status["modes"], json!(["keyword", "hybrid"]));

    // Two queries were embedded, counted apart from document embeddings;
    // a keyword search embeds nothing.
    assert_eq!(counter(&lab, |s| &s.query_embeddings), 2);
    let keyword = search(
        &t.editor,
        &t.p1,
        json!({ "query": "hoàn tiền thẻ", "mode": "keyword" }),
    );
    assert_eq!(keyword.json()["mode_used"], "keyword");
    let models = t.op.request("GET", "/api/v1/admin/models", None).json();
    assert_eq!(models["embedding"]["query_embeddings"], 2);
    assert_eq!(models["embedding"]["document_embeddings"], documents);
    let queries: Vec<String> = fake
        .seen()
        .into_iter()
        .filter(|input| input.starts_with("query: "))
        .collect();
    assert_eq!(queries, ["query: hoàn tiền thẻ", "query: hoàn tiền thẻ"]);

    // LAN08: the model breaks while a new document is being embedded. The
    // new text is found at once by keywords, with a warning; an explicit
    // hybrid search is refused; nothing half-done is stored.
    fake.fail(true);
    create(&t.editor, &t.p1, "codes/errors.md", ERRORS);
    let reply = search(&t.editor, &t.p1, json!({ "query": "PAY-409" }));
    assert_eq!(reply.status, 200, "{}", reply.body);
    let body = reply.json();
    assert_eq!(body["mode_used"], "keyword");
    assert_eq!(body["warnings"], json!(["query_embedding_failed"]));
    assert_eq!(body["hits"][0]["path"], "codes/errors.md");
    assert_eq!(counter(&lab, |s| &s.query_failures), 1);
    let hybrid = search(
        &t.editor,
        &t.p1,
        json!({ "query": "PAY-409", "mode": "hybrid" }),
    );
    assert_eq!(
        (hybrid.status, hybrid.code()),
        (503, "hybrid_unavailable".to_owned())
    );
    let st = status(&t.editor, &t.p1);
    assert_eq!(st["modes"], json!(["keyword"]));
    assert_eq!(st["warnings"], json!(["embedding_pending"]));
    let stored = lab.count(
        "SELECT count(*) FROM chunk_embeddings ce JOIN chunks c ON c.pk = ce.chunk_pk WHERE instr(c.source_text, ?1) > 0",
        "PAY-409".to_owned(),
    );
    assert_eq!(stored, 0);

    // A new revision while vectors are being made: the new text is served
    // by keywords, never the old revision's vector mixed in.
    fake.fail(false);
    let (entered, release) = fake.hold();
    lab.state().models().wake();
    entered
        .recv_timeout(Duration::from_secs(20))
        .expect("batch started");
    let reply = search(&t.editor, &t.p1, json!({ "query": "PAY-409" })).json();
    assert_eq!(reply["mode_used"], "keyword");
    assert_eq!(reply["warnings"], json!(["embedding_pending"]));
    release.send(()).expect("release");
    settle(&t.op);
    let back = search(&t.editor, &t.p1, json!({ "query": "PAY-409" })).json();
    assert_eq!(back["mode_used"], "hybrid");
    assert_eq!(back["hits"][0]["path"], "codes/errors.md");
    // A new revision: whatever mode runs, every hit of that document is
    // of its new head, never a chunk of the old revision.
    revise(&t.editor, &t.p1, &policy, Some(POLICY_RENAMED));
    let head = t
        .editor
        .request(
            "GET",
            &format!("/api/v1/projects/{}/documents/{policy}", t.p1),
            None,
        )
        .json()["document"]["head"]["revision_id"]
        .clone();
    let renamed = search(
        &t.editor,
        &t.p1,
        json!({ "query": "hoàn tiền khách lẻ", "k": 10 }),
    )
    .json();
    let hits = renamed["hits"].as_array().expect("hits");
    assert!(hits.iter().any(|hit| {
        hit["section_path"]
            .as_str()
            .expect("section")
            .contains("khách lẻ")
    }));
    for hit in hits.iter().filter(|hit| hit["path"] == "policy/refunds.md") {
        assert_eq!(hit["revision"], head, "{hit}");
    }
}

// ----------------------------------------------------------- reranking ----

/// A reranker row whose files are not on disk: the Hub's own load fails.
fn fake_reranker(name: &str) -> RerankPreview {
    let graph = "onnx/model.onnx";
    let model = RerankManifest {
        schema: RERANKER_SCHEMA.to_owned(),
        name: name.to_owned(),
        source: "test".to_owned(),
        base_model: "test".to_owned(),
        revision: "0".to_owned(),
        license: "Apache-2.0".to_owned(),
        max_tokens: 512,
        min_best: 0.0,
        min_each: -5.0,
        graph: graph.to_owned(),
        reference: vec![Reference {
            query: "q".to_owned(),
            passage: "p".to_owned(),
            score: 1.0,
        }],
        reference_tolerance: 0.1,
        files: TOKENIZER_FILES
            .iter()
            .copied()
            .chain([graph])
            .map(|file| (file.to_owned(), sha256_hex(name.as_bytes())))
            .collect(),
    };
    RerankPreview {
        id: model.id(),
        fingerprint: model.fingerprint(),
        model,
        runtime: fake_preview("runtime", 8).runtime,
        probe: RerankProbe {
            pairs: 1,
            worst_difference: 0.0,
        },
    }
}

/// Scores a passage 1 when it contains `favourite`, else -1. Optionally
/// holds inside the first passage until the test lets it go.
struct FakeScorer {
    id: String,
    favourite: &'static str,
    questions: Mutex<Vec<String>>,
    hold: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
    fail: AtomicBool,
}

impl FakeScorer {
    /// The next passage signals `entered` and waits for `release`.
    fn hold(&self) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        *self.hold.lock().expect("hold") = Some((entered_tx, release_rx));
        (entered_rx, release_tx)
    }
}

impl Scorer for FakeScorer {
    fn model_id(&self) -> &str {
        &self.id
    }
    fn min_best(&self) -> f32 {
        0.0
    }
    fn min_each(&self) -> f32 {
        -5.0
    }
    fn score(&self, question: &str, passage: &str) -> Result<f32, ModelError> {
        let held = self.hold.lock().expect("hold").take();
        if let Some((entered, release)) = held {
            let _ = entered.send(());
            let _ = release.recv_timeout(Duration::from_secs(20));
        }
        if self.fail.load(Ordering::SeqCst) {
            return Err(ModelError::Inference("fake reranker is out".to_owned()));
        }
        self.questions
            .lock()
            .expect("questions")
            .push(question.to_owned());
        Ok(if passage.contains(self.favourite) {
            1.0
        } else {
            -1.0
        })
    }
}

/// A Hub with vectors for every chunk and a published reranker whose files
/// are absent, as after a restart with a broken install.
fn rerank_lab(row: &RerankPreview) -> (Lab, Team) {
    let m1 = fake_preview("fake-one", 8);
    let mut lab = Lab::new(&m1);
    let recorded = row.clone();
    registry::change(&lab.store(), move |tx| {
        rerank_registry::record_import(tx, &recorded, None)?;
        rerank_registry::publish(tx, &recorded.id, None)?;
        Ok(())
    })
    .expect("reranker");
    lab.restart();
    lab.install(&Fake::new(&m1));
    lab.state().models().set_min_similarity(-1.0);
    let t = team(&lab);
    create(&t.editor, &t.p1, "policy/refunds.md", POLICY);
    settle(&t.op);
    (lab, t)
}

fn install_scorer(lab: &Lab, id: &str) -> Arc<FakeScorer> {
    let scorer = Arc::new(FakeScorer {
        id: id.to_owned(),
        favourite: "Nội thành",
        questions: Mutex::new(Vec::new()),
        hold: Mutex::new(None),
        fail: AtomicBool::new(false),
    });
    lab.state()
        .models()
        .rerankers()
        .install(Arc::clone(&scorer) as Arc<dyn Scorer>, None);
    scorer
}

#[test]
fn a_reranker_orders_hybrid_answers_and_never_makes_a_search_fail() {
    let row = fake_reranker("fake-reranker");
    let (lab, t) = rerank_lab(&row);
    let question = json!({ "query": "hoàn tiền thẻ" });
    let ask = |warnings: Value| {
        let reply = search(&t.editor, &t.p1, question.clone());
        assert_eq!(reply.status, 200, "{}", reply.body);
        let body = reply.json();
        assert_eq!(body["mode_used"], "hybrid");
        assert_eq!(body["warnings"], warnings);
        body
    };
    let reranking = || {
        let body = t.op.request("GET", "/api/v1/admin/models", None).json();
        (body["reranking"].clone(), body["rerankers"].clone())
    };

    // Published but unusable: the operator sees why, searches go on.
    let (now, rows) = reranking();
    assert_eq!(
        (&now["state"], &now["error_code"], &now["reranker_id"]),
        (&json!("failed"), &json!("file_missing"), &json!(row.id))
    );
    assert_eq!(rows[0]["state"], "active");
    let fused = ask(json!(["reranker_unavailable"]));
    let fused_ids = chunk_ids(&fused);
    assert!(fused_ids.len() > 1);

    // In use: its favourite comes first.
    let scorer = install_scorer(&lab, &row.id);
    let best = ask(json!([]));
    assert_eq!(best["hits"][0]["heading"], "Nội thành");
    // The scores stay in the Hub.
    assert!(!best.to_string().contains("score"), "{best}");
    let asked = scorer.questions.lock().expect("questions").clone();
    assert!(asked.iter().all(|q| q == "hoàn tiền thẻ") && !asked.is_empty());
    // A keyword search does not use it.
    let keyword = search(
        &t.editor,
        &t.p1,
        json!({ "query": "hoàn tiền thẻ", "mode": "keyword" }),
    );
    assert_eq!(keyword.json()["mode_used"], "keyword");
    assert_eq!(
        scorer.questions.lock().expect("questions").len(),
        asked.len()
    );

    // Too slow: the fused order, at the deadline and not later.
    let rerankers = lab.state().models().rerankers();
    rerankers.set_budget(Duration::from_millis(300));
    let (entered, release) = scorer.hold();
    let started = Instant::now();
    let late = ask(json!(["rerank_timeout"]));
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(chunk_ids(&late), fused_ids);
    entered.try_recv().expect("the scorer was asked");
    release.send(()).expect("release");
    rerankers.set_budget(Duration::from_secs(20));
    // Broken: the same.
    scorer.fail.store(true, Ordering::SeqCst);
    assert_eq!(chunk_ids(&ask(json!(["rerank_failed"]))), fused_ids);
    scorer.fail.store(false, Ordering::SeqCst);
    assert_eq!(ask(json!([]))["hits"][0]["heading"], "Nội thành");
    let (now, _) = reranking();
    assert_eq!(
        (
            &now["state"],
            &now["questions"],
            &now["timeouts"],
            &now["busy"],
            &now["failures"]
        ),
        (&json!("ready"), &json!(2), &json!(1), &json!(0), &json!(1))
    );

    // Only operators change it; one that does not load is not published.
    let path = |id: &str, action: &str| format!("/api/v1/admin/rerankers/{id}/{action}");
    for action in ["publish", "retire"] {
        let refused = t.editor.request("POST", &path(&row.id, action), None);
        assert_eq!(
            (refused.status, refused.code()),
            (403, "operator_required".to_owned())
        );
    }
    let other = fake_reranker("another");
    let recorded = other.clone();
    registry::change(&lab.store(), move |tx| {
        rerank_registry::record_import(tx, &recorded, None)
    })
    .expect("another");
    let refused = t.op.request("POST", &path(&other.id, "publish"), None);
    assert_eq!(
        (refused.status, refused.code()),
        (422, "file_missing".to_owned())
    );
    let unknown = t.op.request("POST", &path("rnothere", "retire"), None);
    assert_eq!(
        (unknown.status, unknown.code()),
        (404, "model_not_found".to_owned())
    );
    assert_eq!(ask(json!([]))["hits"][0]["heading"], "Nội thành");

    // Retired: the fused order again, nothing to warn about.
    let retired = t.op.request("POST", &path(&row.id, "retire"), None);
    assert_eq!(retired.status, 200, "{}", retired.body);
    let retired = retired.json();
    assert_eq!(retired["reranker"]["state"], "retired");
    assert_eq!(retired["reranking"]["state"], "off");
    assert_eq!(chunk_ids(&ask(json!([]))), fused_ids);
    let audited = |action: &str| {
        lab.count(
            "SELECT count(*) FROM audit WHERE action = ?1",
            action.to_owned(),
        )
    };
    assert_eq!(
        (audited("reranker.publish"), audited("reranker.retire")),
        (2, 2)
    );
}

#[test]
fn access_lost_while_the_reranker_runs_stops_the_answer() {
    let row = fake_reranker("fake-reranker");
    let (lab, t) = rerank_lab(&row);
    let scorer = install_scorer(&lab, &row.id);
    lab.state()
        .models()
        .rerankers()
        .set_budget(Duration::from_secs(20));
    let path = format!("/api/v1/projects/{}/search", t.p1);
    let question = json!({ "query": "hoàn tiền thẻ" });

    // A device whose binding is revoked while its question is scored.
    let token = pair(lab.addr, &t.editor, &t.p1);
    let device = || device_call(lab.addr, "POST", &path, Some(&token), Some(&question));
    assert_eq!(device().status, 200);
    let (entered, release) = scorer.hold();
    let reply = std::thread::scope(|scope| {
        let asked = scope.spawn(device);
        entered
            .recv_timeout(Duration::from_secs(20))
            .expect("scoring");
        let bindings = t.editor.request("GET", "/api/v1/bindings", None).json();
        let id = bindings["bindings"][0]["id"].as_str().expect("binding");
        let revoked =
            t.editor
                .request("POST", &format!("/api/v1/bindings/{id}/revoke"), Some("{}"));
        assert_eq!(revoked.status, 200, "{}", revoked.body);
        release.send(()).expect("release");
        asked.join().expect("search")
    });
    assert_eq!(
        (reply.status, reply.code()),
        (401, "credential_revoked".to_owned())
    );
    assert!(!reply.body.contains("Hoàn tiền"), "{}", reply.body);
    assert_eq!(
        lab.count(
            "SELECT count(*) FROM audit WHERE action = 'search' AND reason = ?1",
            "credential_revoked".to_owned(),
        ),
        1
    );

    // A session signed out in another tab.
    let (entered, release) = scorer.hold();
    let reply = std::thread::scope(|scope| {
        let asked = scope.spawn(|| t.editor.request("POST", &path, Some(&question.to_string())));
        entered
            .recv_timeout(Duration::from_secs(20))
            .expect("scoring");
        let out = t.editor.request("POST", "/api/v1/auth/logout", None);
        assert!(out.status < 300, "{}", out.body);
        release.send(()).expect("release");
        asked.join().expect("search")
    });
    assert_eq!(reply.status, 401, "{}", reply.body);
    assert!(!reply.body.contains("Hoàn tiền"), "{}", reply.body);
}
