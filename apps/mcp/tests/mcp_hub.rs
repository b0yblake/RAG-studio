//! L06-T01 and L06-T02 end to end on loopback: the real `rag-mcp.exe`,
//! driven over stdio by the rmcp client SDK (and by raw JSON-RPC lines),
//! against an in-process Hub (`dev` profile). Reader B's device is paired to
//! P1 with the bridge library and a temporary folder is approved as its
//! repository. Checked: exactly three read-only tools, unknown fields
//! refused, the binding's project only (ids of P2 give nothing), stale
//! snapshot, Hub stopped and back in the same session, revocation on the
//! next call, a disconnected folder, startup refusals before any handshake,
//! a deadline and a cancelled call, stdout carrying JSON-RPC only, and the
//! K03 rule cases again through stdio. Lab accounts and fixture text only.
#![cfg(windows)]

#[path = "../../hub/tests/common/mod.rs"]
mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use common::Browser;
use rag_bridge::hub::{PairProgress, PairRequest};
use rag_bridge::store::{self, Home, Purpose};
use rag_documents::rules;
use rag_hub::runtime::NetProfile;
use rag_hub::{Hub, HubConfig, RunningHub};
use rag_store::{Store, StoreError};
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::{RunningService, ServiceError};
use rmcp::transport::TokioChildProcess;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};

const PASSWORD: &str = "lab only passphrase 0001";
const P1_TEXT: &str = "# Đối soát\n\n## Nội bộ\nALPHA731 được xử lý sau 24 giờ.\n";
const P1_V2: &str = "# Đối soát\n\n## Nội bộ\nALPHA731 được xử lý sau 48 giờ.\n";
const P2_TEXT: &str = "# Đối soát\n\n## Liên ngân hàng\nBRAVO942 được xử lý sau 10 phút.\n";
const MAX_LINE: usize = 64 * 1024;
const BEFORE: &str = "2026-12-31T23:59:59Z";
const AT: &str = "2027-01-01T00:00:00Z";
/// Within the 30-day life of a binding paired at BEFORE.
const LATER: &str = "2027-01-15T00:00:00Z";

// ------------------------------------------------------------------ lab ----

struct Lab {
    _dir: tempfile::TempDir,
    root: rag_core::data_root::DataRoot,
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

fn start(
    rt: &tokio::runtime::Runtime,
    root: &rag_core::data_root::DataRoot,
    bind: SocketAddr,
) -> RunningHub {
    let started = Instant::now();
    let hub = loop {
        let config = HubConfig {
            data_root: root.clone(),
            bind,
            web_dir: None,
            net: NetProfile::Dev,
        };
        match rt.block_on(Hub::start(config)) {
            Ok(hub) => break hub,
            // The previous listener on this port may still be closing.
            Err(error) if started.elapsed() < Duration::from_secs(10) => {
                eprintln!("hub start retry: {error}");
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(error) => panic!("hub: {error}"),
        }
    };
    while common::get(hub.local_addr(), "/readyz").0 != 200 {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "hub never became ready"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    hub
}

impl Lab {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = common::data_root(dir.path());
        rag_hub::admin::create_operator(&root, "operator", "Operator", PASSWORD).expect("operator");
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("runtime");
        let hub = start(&rt, &root, "127.0.0.1:0".parse().expect("bind"));
        let addr = hub.local_addr();
        Self {
            _dir: dir,
            root,
            rt,
            hub: Some(hub),
            addr,
        }
    }

    fn stop(&mut self) {
        if let Some(hub) = self.hub.take() {
            self.rt.block_on(hub.shutdown()).expect("shutdown");
        }
    }

    /// Starts the Hub again on the same address and data root.
    fn restart(&mut self) {
        self.stop();
        let hub = start(&self.rt, &self.root, self.addr);
        assert_eq!(hub.local_addr(), self.addr);
        self.hub = Some(hub);
    }

    fn clock(&self, utc: Option<&str>) {
        self.hub.as_ref().expect("hub").state().set_test_clock(utc);
    }

    fn store(&self) -> Arc<Store> {
        self.hub
            .as_ref()
            .expect("hub")
            .state()
            .store()
            .expect("store ready")
    }

    fn signed_in(&self, login: &str) -> Browser<'static> {
        let mut browser = Browser::dev(self.addr);
        let reply = browser.login(login, PASSWORD);
        assert_eq!(reply.status, 200, "login {login}: {}", reply.body);
        browser
    }

    fn hub_url(&self) -> String {
        format!("http://{}", self.addr)
    }
}

// ------------------------------------------------------------ documents ----

static KEYS: AtomicUsize = AtomicUsize::new(0);

fn wait_job(who: &Browser<'_>, location: &str) -> Value {
    let started = Instant::now();
    loop {
        let reply = who.request("GET", location, None);
        assert_eq!(reply.status, 200, "{}", reply.body);
        let job = reply.json()["job"].clone();
        if !matches!(
            job["state"].as_str(),
            Some("queued" | "indexing" | "validating")
        ) {
            return job;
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
    let key = format!(
        "mcp-test-{}-{}",
        std::process::id(),
        KEYS.fetch_add(1, Ordering::Relaxed)
    );
    let reply = who.request_with(
        "POST",
        &format!("/api/v1/projects/{project}/documents/{doc}/publish"),
        &[("If-Match", &etag), ("Idempotency-Key", &key)],
        Some(&json!({ "draft_id": draft, "base_revision_id": base }).to_string()),
    );
    assert_eq!(reply.status, 202, "{}", reply.body);
    let job = wait_job(who, reply.header("location").expect("location"));
    assert_eq!(job["state"], "published", "{job}");
}

/// Creates `path` and publishes it unless `draft_only`; returns its id.
fn doc_at(who: &Browser<'_>, project: &str, path: &str, text: &str, draft_only: bool) -> String {
    let body = json!({ "path": path, "content": text }).to_string();
    let created = who.request(
        "POST",
        &format!("/api/v1/projects/{project}/documents"),
        Some(&body),
    );
    assert_eq!(created.status, 201, "{}", created.body);
    let doc = created.json()["document"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let draft = created.json()["draft"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    if !draft_only {
        publish(who, project, &doc, &draft);
    }
    doc
}

/// Publishes new content for an existing document.
fn republish(who: &Browser<'_>, project: &str, doc: &str, text: &str) {
    let reply = who.request(
        "POST",
        &format!("/api/v1/projects/{project}/documents/{doc}/drafts"),
        Some(&json!({ "content": text }).to_string()),
    );
    assert_eq!(reply.status, 201, "{}", reply.body);
    let draft = reply.json()["draft"]["id"].as_str().expect("id").to_owned();
    publish(who, project, doc, &draft);
}

fn withdraw(who: &Browser<'_>, project: &str, doc: &str) {
    let path = format!("/api/v1/projects/{project}/documents/{doc}");
    let meta = who.request("GET", &path, None);
    let etag = meta.header("etag").expect("etag").to_owned();
    let reply = who.request_with(
        "POST",
        &format!("{path}/withdraw"),
        &[("If-Match", &etag)],
        Some(&json!({ "reason": "lab: thu hồi" }).to_string()),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    if let Some(job) = reply.json()["job"]["id"].as_str() {
        let job = wait_job(who, &format!("/api/v1/projects/{project}/jobs/{job}"));
        assert_eq!(job["state"], "published", "{job}");
    }
}

/// A rule relation from the admin fixture (no screen before L12).
#[allow(clippy::too_many_arguments)]
fn approve(
    lab: &Lab,
    project: &str,
    rule: &str,
    doc: &str,
    from: &str,
    supersedes: Option<&str>,
    requires: &[&str],
    origin: rules::Origin,
) -> String {
    let (project, rule, doc, from) = (
        project.to_owned(),
        rule.to_owned(),
        doc.to_owned(),
        from.to_owned(),
    );
    let supersedes = supersedes.map(str::to_owned);
    let requires: Vec<String> = requires.iter().map(|d| (*d).to_owned()).collect();
    lab.store()
        .write(move |tx| {
            let who = tx.query_row(
                "SELECT id, login, display_name FROM users WHERE login = 'admin1'",
                [],
                |row| {
                    Ok(rag_auth::Principal {
                        user_id: row.get(0)?,
                        login: row.get(1)?,
                        display_name: row.get(2)?,
                        hub_operator: false,
                    })
                },
            )?;
            let requires: Vec<&str> = requires.iter().map(String::as_str).collect();
            Ok(rules::approve(
                tx,
                &who,
                &project,
                &rules::NewRuleVersion {
                    rule_id: &rule,
                    scope: "payments",
                    document_id: &doc,
                    effective_from: &from,
                    effective_to: None,
                    supersedes: supersedes.as_deref(),
                    requires: &requires,
                    origin,
                },
                None,
            )?)
        })
        .map_err(|error: StoreError| error.to_string())
        .expect("store")
        .expect("approve")
        .id
}

/// admin1 runs P1, admin2 runs P2; reader B reads P1, reader C reads P2.
struct Team {
    lab: Lab,
    admin1: Browser<'static>,
    reader_b: Browser<'static>,
    reader_c: Browser<'static>,
    p1: String,
    p2: String,
    p1_doc: String,
}

fn team() -> Team {
    let lab = Lab::new();
    let op = lab.signed_in("operator");
    let mut ids = std::collections::HashMap::new();
    for login in ["admin1", "admin2", "readerb", "readerc"] {
        let body = json!({ "login": login, "display_name": login, "password": PASSWORD });
        let reply = op.request("POST", "/api/v1/users", Some(&body.to_string()));
        assert_eq!(reply.status, 201, "create {login}: {}", reply.body);
        ids.insert(
            login,
            reply.json()["user"]["id"].as_str().expect("id").to_owned(),
        );
    }
    let project = |admin: &str| {
        let body = json!({ "name": "Payments", "admin_user_id": ids[admin] }).to_string();
        let reply = op.request("POST", "/api/v1/projects", Some(&body));
        assert_eq!(reply.status, 201, "project: {}", reply.body);
        reply.json()["project"]["id"]
            .as_str()
            .expect("id")
            .to_owned()
    };
    let (p1, p2) = (project("admin1"), project("admin2"));
    let admin1 = lab.signed_in("admin1");
    let admin2 = lab.signed_in("admin2");
    for (admin, project, login) in [(&admin1, &p1, "readerb"), (&admin2, &p2, "readerc")] {
        let body = json!({ "login": login, "role": "reader" }).to_string();
        let reply = admin.request(
            "POST",
            &format!("/api/v1/projects/{project}/members"),
            Some(&body),
        );
        assert_eq!(reply.status, 201, "member {login}: {}", reply.body);
    }
    let p1_doc = doc_at(&admin1, &p1, "business/payment.md", P1_TEXT, false);
    doc_at(&admin2, &p2, "business/payment.md", P2_TEXT, false);
    Team {
        reader_b: lab.signed_in("readerb"),
        reader_c: lab.signed_in("readerc"),
        admin1,
        lab,
        p1,
        p2,
        p1_doc,
    }
}

// --------------------------------------------------------------- device ----

struct Quiet;

impl PairProgress for Quiet {
    fn claimed(&mut self, _: &str, _: &str) {}
}

/// Pairs a device of `person` to `project` with the bridge library (the code
/// typed on the device, the person confirming on the Web), then approves
/// `repo` as its folder, as `rag-bridge connect` does. Returns the binding.
fn pair_device(lab: &Lab, person: &Browser<'_>, home: &Path, project: &str, repo: &Path) -> String {
    let body = json!({ "project_id": project, "channel": "internal", "device_label": "Laptop B" });
    let issued = person.request("POST", "/api/v1/pairings", Some(&body.to_string()));
    assert_eq!(issued.status, 201, "{}", issued.body);
    let pairing = issued.json()["pairing"].clone();
    let id = pairing["id"].as_str().expect("id").to_owned();
    let code = pairing["code"].as_str().expect("code").to_owned();
    let (hub, project_id, home_dir) = (lab.hub_url(), project.to_owned(), home.to_path_buf());
    let device = std::thread::spawn(move || {
        let home = Home::at(home_dir);
        rag_bridge::hub::pair(
            &home,
            &PairRequest {
                purpose: Purpose::Read,
                hub: &hub,
                project_id: &project_id,
                device_name: "B-PC",
                ca_file: None,
                resolve: None,
                code: &code,
                channel: None,
            },
            &mut Quiet,
            Duration::from_secs(60),
        )
    });
    let started = Instant::now();
    loop {
        let shown = person.request("GET", &format!("/api/v1/pairings/{id}"), None);
        if shown.json()["pairing"]["state"] == "claimed" {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "never claimed");
        std::thread::sleep(Duration::from_millis(50));
    }
    let confirmed = person.request(
        "POST",
        &format!("/api/v1/pairings/{id}/confirm"),
        Some(&json!({ "project_id": project }).to_string()),
    );
    assert_eq!(confirmed.status, 201, "{}", confirmed.body);
    let record = device.join().expect("pair thread").expect("paired");
    approve_root(home, &record.binding_id, repo);
    record.binding_id
}

fn approve_root(home: &Path, binding: &str, repo: &Path) {
    let root = store::canonical_dir(repo).expect("root");
    Home::at(home.to_path_buf())
        .update(binding, |r| r.roots.push(root))
        .expect("update")
        .expect("stored");
}

fn set_hub(home: &Path, binding: &str, hub: &str) {
    let hub = hub.to_owned();
    Home::at(home.to_path_buf())
        .update(binding, |r| r.hub = hub)
        .expect("update")
        .expect("stored");
}

// ------------------------------------------------------------------ mcp ----

type Client = RunningService<RoleClient, ()>;

fn mcp_command(home: &Path, binding: &str, project_dir: &Path) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(env!("CARGO_BIN_EXE_rag-mcp"));
    cmd.arg("--binding")
        .arg(binding)
        .env("RAG_BRIDGE_HOME", home)
        .env("CLAUDE_PROJECT_DIR", project_dir)
        // The host's own working folder does not decide: the project dir does.
        .current_dir(std::env::temp_dir());
    cmd
}

/// Starts rag-mcp with the rmcp client SDK; stderr is collected.
fn connect(lab: &Lab, cmd: tokio::process::Command) -> (Client, mpsc::Receiver<String>) {
    lab.rt.block_on(async {
        let (transport, stderr) = TokioChildProcess::builder(cmd)
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn rag-mcp");
        let (tx, rx) = mpsc::channel();
        if let Some(mut stderr) = stderr {
            tokio::spawn(async move {
                use tokio::io::AsyncReadExt;
                let mut text = String::new();
                let _ = stderr.read_to_string(&mut text).await;
                let _ = tx.send(text);
            });
        }
        let client = ().serve(transport).await.expect("handshake");
        (client, rx)
    })
}

fn call(
    lab: &Lab,
    client: &Client,
    tool: &str,
    args: Value,
) -> Result<CallToolResult, ServiceError> {
    let Value::Object(args) = args else {
        panic!("arguments must be an object")
    };
    lab.rt.block_on(
        client
            .peer()
            .call_tool(CallToolRequestParams::new(tool.to_owned()).with_arguments(args)),
    )
}

/// The tool's JSON and whether it is an error result.
fn reply(result: &CallToolResult) -> (Value, bool) {
    assert_eq!(result.content.len(), 1, "one text block");
    let text = &result.content[0].as_text().expect("text").text;
    assert!(
        text.len() + 256 <= MAX_LINE,
        "reply of {} bytes is over the budget",
        text.len()
    );
    (
        serde_json::from_str(text).expect("tool text is JSON"),
        result.is_error == Some(true),
    )
}

fn ok(lab: &Lab, client: &Client, tool: &str, args: Value) -> Value {
    let (value, error) = reply(&call(lab, client, tool, args).expect("call"));
    assert!(!error, "{tool} failed: {value}");
    value
}

fn failed(lab: &Lab, client: &Client, tool: &str, args: Value) -> Value {
    let (value, error) = reply(&call(lab, client, tool, args).expect("call"));
    assert!(error, "{tool} should fail: {value}");
    assert_eq!(value["status"], "error", "{value}");
    value
}

fn close(lab: &Lab, client: Client, stderr: &mpsc::Receiver<String>) -> String {
    lab.rt.block_on(client.cancel()).expect("close");
    stderr
        .recv_timeout(Duration::from_secs(10))
        .unwrap_or_default()
}

fn docs(value: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for hit in value["hits"].as_array().expect("hits") {
        let doc = hit["doc_id"].as_str().expect("doc").to_owned();
        if !out.contains(&doc) {
            out.push(doc);
        }
    }
    out
}

/// A TLS endpoint presenting `leaf` for `hub.lab.internal` (it only does the
/// handshake). Returns its port.
fn tls_endpoint(leaf: &common::pki::Leaf) -> u16 {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let certs: Vec<CertificateDer<'static>> =
        CertificateDer::pem_slice_iter(leaf.cert_pem.as_bytes())
            .map(|cert| cert.expect("cert"))
            .collect();
    let key = PrivateKeyDer::from_pem_slice(leaf.key_pem.as_bytes()).expect("key");
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = Arc::new(
        rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("versions")
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .expect("server cert"),
    );
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        for stream in listener.incoming().take(16) {
            let Ok(mut tcp) = stream else { return };
            let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
            let mut conn = rustls::ServerConnection::new(config.clone()).expect("conn");
            let _ = conn.complete_io(&mut tcp);
        }
    });
    port
}

/// A listener that accepts and never answers.
fn silent_hub() -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("addr"));
    let handle = std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in listener.incoming().take(8) {
            match stream {
                Ok(stream) => held.push(stream),
                Err(_) => return,
            }
        }
    });
    (url, handle)
}

// ---------------------------------------------------------------- tests ----

#[test]
fn three_read_only_tools_answer_for_the_bound_project_only() {
    let mut t = team();
    let home_dir = tempfile::tempdir().expect("home");
    let repo = tempfile::tempdir().expect("repo");
    let home = home_dir.path();
    let binding = pair_device(&t.lab, &t.reader_b, home, &t.p1, repo.path());
    let (client, stderr) = connect(&t.lab, mcp_command(home, &binding, repo.path()));

    // Exactly three tools, read-only, closed schemas.
    let tools = t
        .lab
        .rt
        .block_on(client.peer().list_all_tools())
        .expect("list");
    let mut names: Vec<String> = tools.iter().map(|tool| tool.name.to_string()).collect();
    names.sort();
    assert_eq!(names, ["get_chunk", "index_status", "search_knowledge"]);
    for tool in &tools {
        let hints = tool.annotations.as_ref().expect("annotations");
        assert_eq!(hints.read_only_hint, Some(true));
        assert_eq!(
            tool.input_schema.get("additionalProperties"),
            Some(&Value::Bool(false))
        );
    }
    let info = client.peer_info().expect("server info");
    assert_eq!(
        info.server_info.as_ref().map(|s| s.name.as_str()),
        Some("rag-studio")
    );
    assert!(info.capabilities.resources.is_none() && info.capabilities.prompts.is_none());

    // index_status: the binding's project and channel.
    let status = ok(&t.lab, &client, "index_status", json!({}));
    assert_eq!(status["project_id"], t.p1.as_str());
    assert_eq!(status["channel"], "internal");
    assert_eq!(status["fresh"], true);
    let snapshot = status["snapshot"].as_str().expect("snapshot").to_owned();

    // search_knowledge: k=3 by default, sources with lines and revision.
    let found = ok(
        &t.lab,
        &client,
        "search_knowledge",
        json!({"query": "ALPHA731"}),
    );
    assert_eq!(found["status"], "ok");
    assert_eq!(found["project_id"], t.p1.as_str());
    assert_eq!(found["snapshot"], snapshot.as_str());
    let hit = found["hits"][0].clone();
    assert!(hit["excerpt"].as_str().expect("excerpt").contains("24 giờ"));
    assert_eq!(hit["locator"]["line_start"], 4);
    assert!(hit["revision"].is_string() && hit["source_url"].is_string());
    let chunk = hit["chunk_id"].as_str().expect("chunk").to_owned();
    let none = ok(
        &t.lab,
        &client,
        "search_knowledge",
        json!({"query": "BRAVO942"}),
    );
    assert_eq!(
        (none["status"].as_str(), docs(&none).len()),
        (Some("no_match"), 0),
        "P2's text is not reachable from P1's binding"
    );

    // get_chunk: one window of that chunk, same snapshot.
    let window = ok(
        &t.lab,
        &client,
        "get_chunk",
        json!({"chunk_id": chunk, "snapshot": snapshot}),
    );
    assert!(window["text"].as_str().expect("text").contains("ALPHA731"));
    assert_eq!(window["project_id"], t.p1.as_str());

    // K04: the excerpt is verbatim at its lines, of the head revision; the
    // window is verbatim source text, nothing added for the index.
    let lines: Vec<&str> = P1_TEXT.lines().collect();
    let at = |key: &str| usize::try_from(hit["locator"][key].as_u64().expect(key)).expect("line");
    let quoted = lines[at("line_start") - 1..at("line_end")].join("\n");
    assert!(
        quoted.contains(hit["excerpt"].as_str().expect("excerpt")),
        "{quoted:?} vs {hit}"
    );
    assert!(P1_TEXT.contains(window["text"].as_str().expect("text").trim_end()));
    let meta = t.reader_b.request(
        "GET",
        &format!("/api/v1/projects/{}/documents/{}", t.p1, t.p1_doc),
        None,
    );
    assert_eq!(meta.status, 200, "{}", meta.body);
    assert_eq!(
        hit["revision"],
        meta.json()["document"]["head"]["revision_id"]
    );
    assert_eq!(window["revision"], hit["revision"]);
    // An edited or forged cursor is refused, typed.
    for cursor in [
        "0.4102444800.00".to_owned(),
        format!("0.4102444800.{}", "a".repeat(64)),
    ] {
        let error = failed(
            &t.lab,
            &client,
            "get_chunk",
            json!({"chunk_id": chunk, "snapshot": snapshot, "cursor": cursor}),
        );
        let code = error["error"]["code"].as_str().expect("code");
        assert!(
            matches!(code, "invalid_cursor" | "cursor_expired"),
            "{error}"
        );
    }

    // Unknown fields, a project or a Hub in the arguments: a typed error
    // before anything reaches the Hub.
    for (tool, args) in [
        ("index_status", json!({"project_id": t.p2})),
        (
            "search_knowledge",
            json!({"query": "BRAVO942", "project_id": t.p2}),
        ),
        (
            "search_knowledge",
            json!({"query": "x", "hub": "http://127.0.0.1:9"}),
        ),
        (
            "get_chunk",
            json!({"chunk_id": chunk, "snapshot": snapshot, "path": "C:/x"}),
        ),
        ("search_knowledge", json!({"query": "x", "k": "3"})),
        ("get_chunk", json!({"snapshot": snapshot})),
    ] {
        let error = failed(&t.lab, &client, tool, args.clone());
        assert_eq!(error["error"]["code"], "invalid_argument", "{tool} {args}");
        assert!(!error.to_string().contains("BRAVO942"), "{error}");
    }
    let unknown = failed(&t.lab, &client, "index_status", json!({"project_id": t.p2}));
    assert!(
        unknown["error"]["message"]
            .as_str()
            .expect("message")
            .contains("unknown field `project_id`"),
        "{unknown}"
    );
    // Out-of-range values are typed tool errors.
    for args in [json!({"query": "x", "k": 11}), json!({"query": ""})] {
        let error = failed(&t.lab, &client, "search_knowledge", args);
        assert_eq!(error["error"]["code"], "invalid_argument");
    }
    let error = failed(
        &t.lab,
        &client,
        "get_chunk",
        json!({"chunk_id": "../../status", "snapshot": snapshot}),
    );
    assert_eq!(error["error"]["code"], "invalid_argument");

    // Ids from P2 (seen by reader C on the Web) give nothing through P1.
    let theirs = t.reader_c.request(
        "POST",
        &format!("/api/v1/projects/{}/search", t.p2),
        Some(&json!({"query": "BRAVO942"}).to_string()),
    );
    let theirs = theirs.json();
    let (p2_chunk, p2_snapshot) = (
        theirs["hits"][0]["chunk_id"]
            .as_str()
            .expect("chunk")
            .to_owned(),
        theirs["snapshot"].as_str().expect("snapshot").to_owned(),
    );
    for args in [
        json!({"chunk_id": p2_chunk, "snapshot": snapshot}),
        json!({"chunk_id": p2_chunk, "snapshot": p2_snapshot}),
        json!({"chunk_id": chunk, "snapshot": p2_snapshot}),
    ] {
        let error = failed(&t.lab, &client, "get_chunk", args.clone());
        assert!(!error.to_string().contains("BRAVO942"), "{args}: {error}");
        let code = error["error"]["code"].as_str().expect("code");
        assert!(
            matches!(code, "not_found" | "stale_snapshot"),
            "{args}: {error}"
        );
    }

    // A new publication: the old snapshot is refused, a new search finds
    // 48 giờ in the same session (nothing cached in the bridge).
    republish(&t.admin1, &t.p1, &t.p1_doc, P1_V2);
    let stale = failed(
        &t.lab,
        &client,
        "get_chunk",
        json!({"chunk_id": chunk, "snapshot": snapshot}),
    );
    assert_eq!(stale["error"]["code"], "stale_snapshot");
    assert!(
        stale["next"]
            .as_str()
            .expect("next")
            .contains("search_knowledge again")
    );
    let fresh = ok(
        &t.lab,
        &client,
        "search_knowledge",
        json!({"query": "ALPHA731"}),
    );
    assert!(
        fresh["hits"][0]["excerpt"]
            .as_str()
            .expect("e")
            .contains("48 giờ")
    );
    assert_ne!(fresh["snapshot"], snapshot.as_str());

    // The Hub stops: a typed network error, never a no_match. It comes back:
    // the same session reads again.
    t.lab.stop();
    let started = Instant::now();
    let down = failed(
        &t.lab,
        &client,
        "search_knowledge",
        json!({"query": "ALPHA731"}),
    );
    assert_eq!(down["error"]["code"], "hub_unreachable", "{down}");
    assert!(
        down["next"]
            .as_str()
            .expect("next")
            .contains("not evidence")
    );
    assert!(started.elapsed() < Duration::from_secs(20));
    t.lab.restart();
    let back = ok(
        &t.lab,
        &client,
        "search_knowledge",
        json!({"query": "ALPHA731"}),
    );
    assert!(
        back["hits"][0]["excerpt"]
            .as_str()
            .expect("e")
            .contains("48 giờ")
    );

    // Revoked on the Web: the very next call fails, though the device still
    // holds its stored token.
    let reader_b = t.lab.signed_in("readerb");
    let revoked = reader_b.request("POST", &format!("/api/v1/bindings/{binding}/revoke"), None);
    assert!(revoked.status < 300, "{}", revoked.body);
    let gone = failed(
        &t.lab,
        &client,
        "search_knowledge",
        json!({"query": "ALPHA731"}),
    );
    assert_eq!(gone["error"]["code"], "credential_revoked", "{gone}");
    assert!(
        gone["next"]
            .as_str()
            .expect("next")
            .contains("pair it again")
    );

    // stderr: bounded, one line per call, never a query or an excerpt.
    let log = close(&t.lab, client, &stderr);
    assert!(log.lines().count() <= 201, "{log}");
    for secret in ["ALPHA731", "BRAVO942", "24 giờ", "48 giờ", "rgd_"] {
        assert!(!log.contains(secret), "stderr leaks {secret}: {log}");
    }
    assert!(log.contains("search_knowledge -> ok"), "{log}");
    // An answered call names the Hub's trace and tells the Hub's time from
    // the network's.
    let answered: Vec<&str> = log.lines().filter(|l| l.contains(" -> ok")).collect();
    for line in &answered {
        let (_, trip) = line
            .split_once("; trace ")
            .unwrap_or_else(|| panic!("{line}"));
        let (trace, times) = trip.split_once(", Hub ").expect("Hub");
        assert_eq!(trace.len(), 36, "{line}");
        let (hub, network) = times.split_once(" ms, network ").expect("network");
        assert!(hub.parse::<f64>().is_ok(), "{line}");
        assert!(
            network.trim_end_matches(" ms").parse::<f64>().is_ok(),
            "{line}"
        );
    }
    // Closing the bridge leaves the Hub serving.
    assert_eq!(common::get(t.lab.addr, "/readyz").0, 200);
}

#[test]
fn the_folder_and_binding_decide_before_any_handshake() {
    let t = team();
    let home_dir = tempfile::tempdir().expect("home");
    let repo = tempfile::tempdir().expect("repo");
    let other = tempfile::tempdir().expect("other");
    let home = home_dir.path();
    let binding = pair_device(&t.lab, &t.reader_b, home, &t.p1, repo.path());
    let run = |binding: &str, dir: Option<&Path>, cwd: &Path, home: &Path| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rag-mcp"));
        cmd.args(["--binding", binding])
            .env("RAG_BRIDGE_HOME", home)
            .env_remove("CLAUDE_PROJECT_DIR")
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = dir {
            cmd.env("CLAUDE_PROJECT_DIR", dir);
        }
        let child = cmd.spawn().expect("spawn");
        // stdin stays open: a server that got past its checks would wait.
        let started = Instant::now();
        // Refusals exit at once; a server that passed its checks is killed.
        let output = wait_or_kill(child, Duration::from_millis(1500));
        assert!(started.elapsed() < Duration::from_secs(10));
        output
    };

    // Another folder, even with the right binding: refused, exit 2, nothing
    // on stdout.
    let (code, stdout, stderr) = run(&binding, Some(other.path()), repo.path(), home);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("not approved"), "{stderr}");
    assert!(stderr.contains(&t.p1), "names the project: {stderr}");

    // A subfolder of the approved repository is served; without
    // CLAUDE_PROJECT_DIR the working folder decides.
    let sub = repo.path().join("src");
    std::fs::create_dir_all(&sub).expect("sub");
    let (code, _, stderr) = run(&binding, Some(&sub), other.path(), home);
    assert_eq!(code, None, "still serving (killed): {stderr}");
    let (code, _, stderr) = run(&binding, None, repo.path(), home);
    assert_eq!(code, None, "still serving (killed): {stderr}");
    let (code, _, stderr) = run(&binding, None, other.path(), home);
    assert_eq!(code, Some(2), "{stderr}");

    // A binding that is not on this machine: exit 4, no other binding used.
    let unknown = "00000000-0000-4000-8000-000000000000";
    let (code, stdout, stderr) = run(unknown, Some(repo.path()), repo.path(), home);
    assert_eq!(code, Some(4), "{stderr}");
    assert!(stdout.is_empty());
    assert!(stderr.contains("not on this machine"), "{stderr}");
    let empty = tempfile::tempdir().expect("empty home");
    let (code, _, _) = run(&binding, Some(repo.path()), repo.path(), empty.path());
    assert_eq!(code, Some(4));

    // Bad arguments: exit 2 before reading anything.
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rag-mcp"));
    let bad = cmd
        .args(["--binding", &binding, "--hub", "http://127.0.0.1:9"])
        .env("RAG_BRIDGE_HOME", home)
        .output()
        .expect("run");
    assert_eq!(bad.status.code(), Some(2));
    assert!(bad.stdout.is_empty());
}

/// Waits for the child, killing it after `limit`: `(exit code or None if
/// killed, stdout, stderr)`.
fn wait_or_kill(mut child: Child, limit: Duration) -> (Option<i32>, String, String) {
    let started = Instant::now();
    let code = loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            break status.code();
        }
        if started.elapsed() > limit {
            child.kill().expect("kill");
            child.wait().expect("wait");
            break None;
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    let mut stdout = String::new();
    let mut stderr = String::new();
    if let Some(mut out) = child.stdout.take() {
        let _ = out.read_to_string(&mut stdout);
    }
    if let Some(mut err) = child.stderr.take() {
        let _ = err.read_to_string(&mut stderr);
    }
    (code, stdout, stderr)
}

#[test]
fn a_disconnected_folder_or_forgotten_binding_stops_the_next_call() {
    let t = team();
    let home_dir = tempfile::tempdir().expect("home");
    let repo = tempfile::tempdir().expect("repo");
    let home = home_dir.path();
    let binding = pair_device(&t.lab, &t.reader_b, home, &t.p1, repo.path());
    let (client, stderr) = connect(&t.lab, mcp_command(home, &binding, repo.path()));
    ok(&t.lab, &client, "index_status", json!({}));
    // This repository disconnected, another folder still approved.
    let other = tempfile::tempdir().expect("other");
    let elsewhere = store::canonical_dir(other.path()).expect("other root");
    Home::at(home.to_path_buf())
        .update(&binding, |r| r.roots = vec![elsewhere])
        .expect("update");
    let error = failed(
        &t.lab,
        &client,
        "search_knowledge",
        json!({"query": "ALPHA731"}),
    );
    assert_eq!(error["error"]["code"], "root_not_approved");
    Home::at(home.to_path_buf())
        .update(&binding, |r| r.roots.clear())
        .expect("update");
    let error = failed(&t.lab, &client, "index_status", json!({}));
    assert_eq!(error["error"]["code"], "root_not_approved");
    approve_root(home, &binding, repo.path());
    ok(&t.lab, &client, "index_status", json!({}));
    assert!(
        Home::at(home.to_path_buf())
            .remove(&binding)
            .expect("forget")
    );
    let error = failed(&t.lab, &client, "index_status", json!({}));
    assert_eq!(error["error"]["code"], "binding_missing");
    close(&t.lab, client, &stderr);
}

#[test]
fn a_hub_certificate_this_machine_does_not_trust_is_a_typed_error() {
    let t = team();
    let home_dir = tempfile::tempdir().expect("home");
    let repo = tempfile::tempdir().expect("repo");
    let home = home_dir.path();
    let binding = pair_device(&t.lab, &t.reader_b, home, &t.p1, repo.path());
    let hub_ca = common::pki::LabCa::new("RAG Lab Hub CA");
    let other_ca = common::pki::LabCa::new("RAG Lab Other CA");
    let ca_files = tempfile::tempdir().expect("ca files");
    let write = |name: &str, pem: String| {
        let path = ca_files.path().join(name);
        std::fs::write(&path, pem).expect("pem");
        path.to_string_lossy().into_owned()
    };
    let (hub_pem, other_pem) = (
        write("hub-ca.pem", hub_ca.pem()),
        write("other-ca.pem", other_ca.pem()),
    );
    for (leaf, ca_file, why) in [
        (
            hub_ca.leaf(&["hub.lab.internal"], false),
            other_pem.clone(),
            "issued by a CA this machine does not trust",
        ),
        (
            hub_ca.leaf(&["hub.lab.internal"], true),
            hub_pem.clone(),
            "expired",
        ),
        (
            hub_ca.leaf(&["other.lab.internal"], false),
            hub_pem.clone(),
            "for another name",
        ),
    ] {
        let port = tls_endpoint(&leaf);
        Home::at(home.to_path_buf())
            .update(&binding, |r| {
                r.hub = format!("https://hub.lab.internal:{port}");
                r.resolve = Some("127.0.0.1".into());
                r.ca_file = Some(ca_file.clone());
            })
            .expect("update");
        let (client, stderr) = connect(&t.lab, mcp_command(home, &binding, repo.path()));
        let error = failed(&t.lab, &client, "index_status", json!({}));
        assert_eq!(error["error"]["code"], "tls_failed", "{why}: {error}");
        assert!(
            error["next"]
                .as_str()
                .expect("next")
                .contains("never bypass TLS")
        );
        close(&t.lab, client, &stderr);
    }
    // Control: the right CA, name and dates pass TLS; this endpoint then
    // closes without HTTP, which is another error than tls_failed.
    let port = tls_endpoint(&hub_ca.leaf(&["hub.lab.internal"], false));
    Home::at(home.to_path_buf())
        .update(&binding, |r| {
            r.hub = format!("https://hub.lab.internal:{port}");
            r.ca_file = Some(hub_pem.clone());
        })
        .expect("update");
    let (client, stderr) = connect(&t.lab, mcp_command(home, &binding, repo.path()));
    let error = failed(&t.lab, &client, "index_status", json!({}));
    let code = error["error"]["code"].as_str().expect("code");
    assert!(matches!(code, "connection_lost" | "bad_reply"), "{error}");
    close(&t.lab, client, &stderr);
}

#[test]
fn a_silent_hub_hits_the_deadline_and_a_cancelled_call_frees_the_session() {
    let t = team();
    let home_dir = tempfile::tempdir().expect("home");
    let repo = tempfile::tempdir().expect("repo");
    let home = home_dir.path();
    let binding = pair_device(&t.lab, &t.reader_b, home, &t.p1, repo.path());
    let (silent, _held) = silent_hub();
    set_hub(home, &binding, &silent);

    // Deadline: a typed error, not a hang.
    let mut cmd = mcp_command(home, &binding, repo.path());
    cmd.env("RAG_MCP_TEST_DEADLINE_MS", "800");
    let (client, stderr) = connect(&t.lab, cmd);
    let started = Instant::now();
    let late = failed(
        &t.lab,
        &client,
        "search_knowledge",
        json!({"query": "ALPHA731"}),
    );
    assert_eq!(late["error"]["code"], "deadline_exceeded");
    assert!(
        late["next"]
            .as_str()
            .expect("next")
            .contains("not evidence")
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    close(&t.lab, client, &stderr);

    // Raw JSON-RPC: a call is cancelled, the session still answers the next
    // request, and closing stdin ends the process quickly although a read
    // is still stuck on the silent Hub.
    let mut child = Command::new(env!("CARGO_BIN_EXE_rag-mcp"))
        .args(["--binding", &binding])
        .env("RAG_BRIDGE_HOME", home)
        .env("CLAUDE_PROJECT_DIR", repo.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    let mut stdin = child.stdin.take().expect("stdin");
    let lines = read_lines(child.stdout.take().expect("stdout"));
    let (log_tx, log) = mpsc::channel();
    let err = child.stderr.take().expect("stderr");
    std::thread::spawn(move || {
        for line in BufReader::new(err).lines().map_while(Result::ok) {
            if log_tx.send(line).is_err() {
                return;
            }
        }
    });
    handshake(&mut stdin, &lines);
    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
               "params": {"name": "search_knowledge", "arguments": {"query": "ALPHA731"}}}),
    );
    std::thread::sleep(Duration::from_millis(300));
    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
               "params": {"requestId": 3, "reason": "lab"}}),
    );
    // The handler stops at once, well before the 40 s deadline (its log line
    // says so); rmcp sends no reply for a cancelled request.
    let started = Instant::now();
    loop {
        let line = log
            .recv_timeout(Duration::from_secs(3).saturating_sub(started.elapsed()))
            .expect("the cancelled call never stopped");
        if line.contains("search_knowledge -> error cancelled") {
            break;
        }
    }
    send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/list"}),
    );
    let listed = wait_for(&lines, 4, Duration::from_secs(5));
    assert_eq!(
        listed["result"]["tools"].as_array().expect("tools").len(),
        3
    );
    drop(stdin);
    let started = Instant::now();
    let (code, _, _) = wait_or_kill(child, Duration::from_secs(8));
    assert!(code.is_some(), "rag-mcp kept running after stdin closed");
    assert!(started.elapsed() < Duration::from_secs(8));
}

fn send(stdin: &mut impl Write, message: Value) {
    let mut line = message.to_string();
    line.push('\n');
    stdin.write_all(line.as_bytes()).expect("write");
    stdin.flush().expect("flush");
}

/// Every stdout line, checked as JSON-RPC 2.0 within the size budget.
fn read_lines(stdout: std::process::ChildStdout) -> mpsc::Receiver<Value> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { return };
            assert!(line.len() <= MAX_LINE, "line of {} bytes", line.len());
            let value: Value = serde_json::from_str(&line)
                .unwrap_or_else(|error| panic!("stdout is not JSON-RPC ({error}): {line}"));
            assert_eq!(value["jsonrpc"], "2.0", "{line}");
            if tx.send(value).is_err() {
                return;
            }
        }
    });
    rx
}

fn wait_for(lines: &mpsc::Receiver<Value>, id: i64, limit: Duration) -> Value {
    let started = Instant::now();
    loop {
        let left = limit.saturating_sub(started.elapsed());
        let message = lines
            .recv_timeout(left)
            .unwrap_or_else(|_| panic!("no reply to request {id}"));
        if message["id"] == id {
            return message;
        }
    }
}

fn handshake(stdin: &mut impl Write, lines: &mpsc::Receiver<Value>) {
    send(
        stdin,
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "raw-lab-client", "version": "0"}}}),
    );
    let init = wait_for(lines, 1, Duration::from_secs(10));
    assert_eq!(init["result"]["serverInfo"]["name"], "rag-studio", "{init}");
    send(
        stdin,
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    );
}

#[test]
fn stdout_carries_only_json_rpc() {
    let t = team();
    let home_dir = tempfile::tempdir().expect("home");
    let repo = tempfile::tempdir().expect("repo");
    let home = home_dir.path();
    let binding = pair_device(&t.lab, &t.reader_b, home, &t.p1, repo.path());
    let mut child = Command::new(env!("CARGO_BIN_EXE_rag-mcp"))
        .args(["--binding", &binding])
        .env("RAG_BRIDGE_HOME", home)
        .env("CLAUDE_PROJECT_DIR", repo.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    let mut stdin = child.stdin.take().expect("stdin");
    let lines = read_lines(child.stdout.take().expect("stdout"));
    handshake(&mut stdin, &lines);
    for (id, method, params) in [
        (2, "tools/list", json!({})),
        (
            3,
            "tools/call",
            json!({"name": "index_status", "arguments": {}}),
        ),
        (
            4,
            "tools/call",
            json!({"name": "search_knowledge", "arguments": {"query": "ALPHA731", "k": 10}}),
        ),
        (
            5,
            "tools/call",
            json!({"name": "search_knowledge", "arguments": {"query": "ALPHA731", "zz": 1}}),
        ),
        (
            6,
            "tools/call",
            json!({"name": "no_such_tool", "arguments": {}}),
        ),
        (7, "resources/list", json!({})),
    ] {
        send(
            &mut stdin,
            json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        );
        let answer = wait_for(&lines, id, Duration::from_secs(20));
        match id {
            2 => assert_eq!(answer["result"]["tools"].as_array().expect("t").len(), 3),
            3 | 4 => assert_eq!(answer["result"]["isError"], false, "{answer}"),
            _ => assert!(
                answer.get("error").is_some() || answer["result"]["isError"] == true,
                "{answer}"
            ),
        }
    }
    drop(stdin);
    let (code, rest, stderr) = wait_or_kill(child, Duration::from_secs(8));
    assert!(code.is_some());
    assert!(rest.is_empty(), "{rest}");
    assert!(!stderr.contains("ALPHA731"), "{stderr}");
}

#[test]
fn k03_rule_cases_hold_through_stdio() {
    let t = team();
    let home_dir = tempfile::tempdir().expect("home");
    let repo = tempfile::tempdir().expect("repo");
    let home = home_dir.path();
    // The device is paired on the fixed clock, so its credential lives
    // through every instant the rules are read at (renewed on the way).
    t.lab.clock(Some(BEFORE));
    let binding = pair_device(&t.lab, &t.reader_b, home, &t.p1, repo.path());
    let p1 = t.p1.clone();
    let approved = rules::Origin::Approved;
    let retention = |hours: u32, code: &str| {
        format!(
            "# Lưu kết quả\n\n## Thời hạn\nGiữ kết quả của cùng Idempotency-Key trong {hours} giờ ({code}).\n"
        )
    };

    // 1. Supersedes at midnight UTC, no publication at the boundary.
    let a = doc_at(
        &t.admin1,
        &p1,
        "policy/v1.md",
        &retention(24, "RET1"),
        false,
    );
    let b = doc_at(
        &t.admin1,
        &p1,
        "policy/v2.md",
        &retention(48, "RET1"),
        false,
    );
    let va = approve(
        &t.lab,
        &p1,
        "retention",
        &a,
        "2026-01-01T00:00:00Z",
        None,
        &[],
        approved,
    );
    approve(&t.lab, &p1, "retention", &b, AT, Some(&va), &[], approved);
    // 2. A draft replacement does not retire A.
    let a2 = doc_at(
        &t.admin1,
        &p1,
        "policy/draft-a.md",
        &retention(24, "DRF2"),
        false,
    );
    let b2 = doc_at(
        &t.admin1,
        &p1,
        "policy/draft-b.md",
        &retention(48, "DRF2"),
        true,
    );
    let va2 = approve(
        &t.lab,
        &p1,
        "r2",
        &a2,
        "2026-01-01T00:00:00Z",
        None,
        &[],
        approved,
    );
    approve(&t.lab, &p1, "r2", &b2, AT, Some(&va2), &[], approved);
    // 3. Migrated data in conflict.
    let b5 = doc_at(
        &t.admin1,
        &p1,
        "policy/conf-b.md",
        &retention(48, "CNF5"),
        false,
    );
    let c5 = doc_at(
        &t.admin1,
        &p1,
        "policy/conf-c.md",
        &retention(72, "CNF5"),
        false,
    );
    approve(&t.lab, &p1, "r5", &b5, AT, None, &[], approved);
    approve(
        &t.lab,
        &p1,
        "r5",
        &c5,
        AT,
        None,
        &[],
        rules::Origin::Migrated,
    );
    // 4. A rule with its required exception.
    let d6 = doc_at(
        &t.admin1,
        &p1,
        "policy/exception.md",
        "# Ngoại lệ\n\n## Hoàn tiền\nGiao dịch hoàn tiền giữ kết quả trong 7 ngày.\n",
        false,
    );
    let b6 = doc_at(
        &t.admin1,
        &p1,
        "policy/req-b.md",
        &retention(48, "REQ6"),
        false,
    );
    approve(&t.lab, &p1, "r6", &b6, AT, None, &[&d6], approved);

    let (client, stderr) = connect(&t.lab, mcp_command(home, &binding, repo.path()));
    let search = |query: &str, k: u32| {
        ok(
            &t.lab,
            &client,
            "search_knowledge",
            json!({"query": query, "k": k}),
        )
    };

    t.lab.clock(Some(BEFORE));
    assert_eq!(docs(&search("RET1", 10)), std::slice::from_ref(&a));
    t.lab.clock(Some(AT));
    let now = search("RET1", 10);
    assert_eq!(
        (now["status"].as_str(), docs(&now)),
        (Some("ok"), vec![b.clone()])
    );
    assert!(
        now["hits"][0]["excerpt"]
            .as_str()
            .expect("e")
            .contains("48 giờ")
    );

    t.lab.clock(Some(LATER));
    assert_eq!(docs(&search("DRF2", 10)), [a2]);

    let conflict = search("CNF5", 3);
    let mut both = docs(&conflict);
    both.sort();
    let mut expected = vec![b5, c5];
    expected.sort();
    assert_eq!(
        (conflict["status"].as_str(), both),
        (Some("conflict"), expected)
    );
    let short = search("CNF5", 1);
    assert_eq!(
        (
            short["status"].as_str(),
            docs(&short).len(),
            short["truncated"].as_bool()
        ),
        (Some("insufficient_evidence"), 0, Some(true))
    );
    assert_eq!(short["warnings"], json!(["group_truncated"]));

    let group = search("REQ6", 3);
    assert_eq!(
        (group["status"].as_str(), docs(&group)),
        (Some("ok"), vec![b6.clone(), d6.clone()])
    );
    assert_eq!(group["hits"][1]["relation"], "required_by");
    assert_eq!(group["hits"][1]["related_doc_id"], b6.as_str());
    withdraw(&t.admin1, &p1, &d6);
    let alone = search("REQ6", 3);
    assert_eq!(
        (
            alone["status"].as_str(),
            docs(&alone).len(),
            alone["truncated"].as_bool()
        ),
        (Some("no_match"), 0, Some(false)),
        "never the rule without its exception"
    );

    // B withdrawn, no replacement: A does not come back.
    withdraw(&t.admin1, &p1, &b);
    let after = search("RET1", 10);
    assert_eq!(
        (after["status"].as_str(), docs(&after).len()),
        (Some("no_match"), 0)
    );
    close(&t.lab, client, &stderr);
}

#[test]
fn the_bridge_crate_graph_has_no_database_or_model() {
    // The release dependency graph of rag-mcp, as Cargo resolves it.
    let output = Command::new(env!("CARGO"))
        .args([
            "tree",
            "-p",
            "rag-mcp",
            "-e",
            "normal",
            "--prefix",
            "none",
            "--offline",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo tree");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let tree = String::from_utf8_lossy(&output.stdout);
    assert!(tree.contains("rmcp v"), "{tree}");
    for banned in [
        "rusqlite",
        "rag-store",
        "rag-index",
        "rag-search",
        "rag-hub",
        "libsqlite3",
        "ort ",
        "candle",
        "fastembed",
    ] {
        assert!(!tree.contains(banned), "rag-mcp depends on {banned}");
    }
}

// ------------------------------------------------------------------ K06 ----

/// One question as a host that follows the tool descriptions asks it: search,
/// stop as soon as the evidence is there, open one partial hit if not, else
/// search once more. Every result line counts, whatever is in it.
#[derive(Debug, Default)]
struct Turn {
    searches: usize,
    gets: usize,
    bytes: usize,
    /// Bytes of excerpt text sent again inside a chunk window.
    repeated: usize,
    text: String,
}

struct Host<'a> {
    stdin: std::process::ChildStdin,
    lines: &'a mpsc::Receiver<Value>,
    id: i64,
}

impl Host<'_> {
    /// Calls a tool; returns its JSON and the bytes of the result line.
    fn call(&mut self, tool: &str, args: Value) -> (Value, usize) {
        self.id += 1;
        send(
            &mut self.stdin,
            json!({"jsonrpc": "2.0", "id": self.id, "method": "tools/call",
                   "params": {"name": tool, "arguments": args}}),
        );
        let answer = wait_for(self.lines, self.id, Duration::from_secs(20));
        let text = answer["result"]["content"][0]["text"]
            .as_str()
            .expect("text");
        assert_eq!(answer["result"]["isError"], false, "{text}");
        (
            serde_json::from_str(text).expect("json"),
            answer.to_string().len() + 1,
        )
    }

    fn ask(&mut self, queries: &[&str], needs: &[&str]) -> Turn {
        let mut turn = Turn::default();
        let enough = |turn: &Turn| needs.iter().all(|need| turn.text.contains(need));
        for query in queries {
            let (found, bytes) = self.call("search_knowledge", json!({ "query": query }));
            turn.searches += 1;
            turn.bytes += bytes;
            let hits = found["hits"].as_array().expect("hits");
            assert!(hits.len() <= 3, "k is 3 unless asked otherwise");
            for hit in hits {
                let excerpt = hit["excerpt"].as_str().expect("excerpt");
                assert!(excerpt.chars().count() <= 520);
                turn.text.push_str(excerpt);
                turn.text.push('\n');
            }
            if enough(&turn) || needs.is_empty() {
                return turn;
            }
            let partial = hits.iter().find(|hit| hit["partial"] == true);
            if let Some(hit) = partial.filter(|_| turn.gets == 0) {
                let (window, bytes) = self.call(
                    "get_chunk",
                    json!({ "chunk_id": hit["chunk_id"], "snapshot": found["snapshot"] }),
                );
                turn.gets += 1;
                turn.bytes += bytes;
                turn.repeated += hit["excerpt"].as_str().expect("excerpt").len();
                turn.text.push_str(window["text"].as_str().expect("text"));
                if enough(&turn) {
                    return turn;
                }
            }
        }
        turn
    }
}

/// K06 through the real `rag-mcp` process: what one question costs, by
/// bytes of every tool result, for questions of one fact and of several
/// conditions. It measures the product's side; how a real AI behaves is
/// checked with that AI (L08-T04).
#[test]
fn k06_one_question_stays_within_its_budget() {
    const TARGET: usize = 12 * 1024;
    let t = team();
    let mut full = 0;
    let mut add = |path: &str, text: &str| {
        full += text.len();
        doc_at(&t.admin1, &t.p1, path, text, false);
    };
    let mut handbook = String::from("# Sổ tay vận hành\n");
    for n in 1..=100 {
        handbook.push_str(&format!(
            "\n## Quy định {n:03}\nPhòng ban số {n:03} lưu hồ sơ loại QD-{n:03} trong {} ngày.\nHồ sơ quá hạn được chuyển sang kho lưu trữ chung của công ty.\n",
            n + 10
        ));
    }
    add("guide/handbook.md", &handbook);
    let filler =
        "Nhân viên ghi nhận yêu cầu, kiểm tra chứng từ và báo lại cho khách trong ngày làm việc.\n"
            .repeat(8);
    add(
        "policy/warranty.md",
        &format!(
            "# Bảo hành\n\n## Đổi máy\nĐổi máy mới trong 30 ngày đầu.\nKhông áp dụng cho máy rơi vỡ.\n\n## Sửa máy\nSửa máy miễn phí trong 12 tháng.\n{filler}Ngoại lệ: pin chỉ được sửa trong 6 tháng.\n"
        ),
    );
    add(
        "policy/shipping.md",
        "# Giao hàng\n\n## Phí giao\nMiễn phí giao hàng cho đơn từ 500 nghìn đồng.\n\n## Vùng xa\nĐơn đi hải đảo cộng thêm 40 nghìn đồng.\n",
    );
    add(
        "policy/transfer.md",
        "# Chuyển khoản\n\n## Hạn mức\nHạn mức chuyển khoản nhanh là 499 triệu đồng một lần.\n\n## Phí\nPhí chuyển khoản nhanh là 3.300 đồng.\n",
    );

    // Three long passages on one subject: the most a search can send.
    for (file, team) in [("a", "miền Bắc"), ("b", "miền Trung"), ("c", "miền Nam")] {
        let line = format!(
            "Đội khảo sát {team} đo độ ẩm, chụp ảnh hiện trường và lập biên bản kiểm định.\n"
        );
        add(
            &format!("survey/{file}.md"),
            &format!("# Khảo sát\n\n## Kiểm định\n{}", line.repeat(10)),
        );
    }

    let home_dir = tempfile::tempdir().expect("home");
    let repo = tempfile::tempdir().expect("repo");
    let binding = pair_device(&t.lab, &t.reader_b, home_dir.path(), &t.p1, repo.path());
    let mut child = Command::new(env!("CARGO_BIN_EXE_rag-mcp"))
        .args(["--binding", &binding])
        .env("RAG_BRIDGE_HOME", home_dir.path())
        .env("CLAUDE_PROJECT_DIR", repo.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    let mut stdin = child.stdin.take().expect("stdin");
    let lines = read_lines(child.stdout.take().expect("stdout"));
    handshake(&mut stdin, &lines);
    let mut host = Host {
        stdin,
        lines: &lines,
        id: 1,
    };

    // (name, queries, what the answer needs, searches, chunks opened)
    type Case<'a> = (&'a str, &'a [&'a str], &'a [&'a str], usize, usize);
    let cases: &[Case<'_>] = &[
        (
            "one fact",
            &["phí chuyển khoản nhanh"],
            &["3.300 đồng"],
            1,
            0,
        ),
        (
            "no accents",
            &["phi chuyen khoan nhanh"],
            &["3.300 đồng"],
            1,
            0,
        ),
        (
            "a code",
            &["hồ sơ QD-042 lưu bao lâu"],
            &["QD-042 trong 52 ngày"],
            1,
            0,
        ),
        (
            "rule and exception side by side",
            &["đổi máy mới trong bao nhiêu ngày"],
            &["30 ngày", "máy rơi vỡ"],
            1,
            0,
        ),
        (
            "exception outside the excerpt",
            &["sửa máy miễn phí mấy tháng"],
            &["12 tháng", "6 tháng"],
            1,
            1,
        ),
        (
            "two conditions of two sections",
            &[
                "miễn phí giao hàng đơn từ bao nhiêu",
                "phụ phí giao đơn đi hải đảo",
            ],
            &["500 nghìn", "40 nghìn"],
            2,
            0,
        ),
        ("nothing to find", &["lịch nghỉ tết dương"], &[], 1, 0),
    ];
    for (name, queries, needs, searches, gets) in cases {
        let turn = host.ask(queries, needs);
        println!(
            "K06 {name}: {} search, {} get, {} bytes ({} sent twice; all sources {full})",
            turn.searches, turn.gets, turn.bytes, turn.repeated
        );
        for need in *needs {
            assert!(turn.text.contains(need), "{name}: {need} missing");
        }
        assert!(turn.searches <= *searches, "{name}: {turn:?}");
        assert_eq!(turn.gets, *gets, "{name}: {turn:?}");
        assert!(turn.bytes <= TARGET, "{name}: {} bytes", turn.bytes);
        assert!(turn.bytes * 3 < full, "{name}: no better than whole files");
    }
    // The most a question may cost: two full searches and one chunk.
    let worst = host.ask(
        &[
            "đội khảo sát lập biên bản kiểm định",
            "khảo sát đo độ ẩm chụp ảnh",
        ],
        &["(không có trong kho)"],
    );
    println!(
        "K06 worst: {} bytes ({} sent twice)",
        worst.bytes, worst.repeated
    );
    assert_eq!((worst.searches, worst.gets), (2, 1));
    assert!(
        worst.bytes > 6 * 1024,
        "the passages are long: {}",
        worst.bytes
    );
    assert!(worst.bytes <= TARGET, "{} bytes", worst.bytes);
    drop(host);
    let (code, _, _) = wait_or_kill(child, Duration::from_secs(8));
    assert!(code.is_some());
}
