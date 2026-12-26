//! One person connected to one Hub through both MCP transports at once: the
//! real `rag-mcp.exe` over stdio with a paired device, and MCP over HTTPS
//! with an OAuth sign-in at the lab identity provider. Every call is made on
//! both and must give the same answer.

#![allow(dead_code)]

use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use rag_bridge::hub::{PairProgress, PairRequest};
use rag_bridge::store::{self, Home, Purpose};
use rmcp::ServiceExt;
use rmcp::service::{ClientLifecycleMode, ServiceError};
use rmcp::transport::TokioChildProcess;
use serde_json::{Value, json};

use crate::common::{Browser, Reply};
use crate::mcp_lab::{self, CLAUDE, Lab, McpClient, allowed, create, ok, result_json, share};

pub const CHANNEL: &str = "claude_cloud";
pub const BOTH: [&str; 2] = ["chatgpt", "claude_cloud"];

// ----------------------------------------------------------- transports ----

struct Quiet;

impl PairProgress for Quiet {
    fn claimed(&mut self, _: &str, _: &str) {}
}

/// Pairs a device of `person` over HTTPS with the bridge library, trusting
/// the lab CA only, and approves `repo` as its folder.
fn pair_device(lab: &Lab, person: &Browser<'_>, home: &Path, project: &str, repo: &Path) -> String {
    let body = json!({ "project_id": project, "channel": CHANNEL, "device_label": "Laptop B" });
    let issued = ok(
        person.request("POST", "/api/v1/pairings", Some(&body.to_string())),
        201,
    )["pairing"]
        .clone();
    let text = |key: &str| issued[key].as_str().expect(key).to_owned();
    let (id, code) = (text("id"), text("code"));
    let ca = lab.dir().join("ca.pem");
    let (hub, project_id, at) = (lab.url(), project.to_owned(), home.to_path_buf());
    let device = std::thread::spawn(move || {
        rag_bridge::hub::pair(
            &Home::at(at),
            &PairRequest {
                purpose: Purpose::Read,
                hub: &hub,
                project_id: &project_id,
                device_name: "B-PC",
                ca_file: ca.to_str(),
                resolve: None,
                code: &code,
                channel: None,
            },
            &mut Quiet,
            Duration::from_secs(60),
        )
    });
    let started = Instant::now();
    while person
        .request("GET", &format!("/api/v1/pairings/{id}"), None)
        .json()["pairing"]["state"]
        != "claimed"
    {
        assert!(started.elapsed() < Duration::from_secs(20), "never claimed");
        std::thread::sleep(Duration::from_millis(50));
    }
    let confirm = json!({ "project_id": project }).to_string();
    let path = format!("/api/v1/pairings/{id}/confirm");
    ok(person.request("POST", &path, Some(&confirm)), 201);
    let record = device.join().expect("pair thread").expect("paired");
    let root = store::canonical_dir(repo).expect("root");
    Home::at(home.to_path_buf())
        .update(&record.binding_id, |r| r.roots.push(root))
        .expect("update")
        .expect("stored");
    record.binding_id
}

/// One person's two connections to one project.
pub struct Pair<'a> {
    pub lab: &'a Lab,
    pub stdio: McpClient,
    pub http: McpClient,
    /// The permissions behind them, for revoking.
    pub device: String,
    pub client: String,
    _dirs: [tempfile::TempDir; 2],
}

/// A reply: the tool's JSON (or the protocol error) and whether it failed.
pub type Answer = (Value, bool);

impl<'a> Pair<'a> {
    pub fn open(lab: &'a Lab, person: &Browser<'_>, subject: &str, project: &str) -> Self {
        let dirs = [0; 2].map(|_| tempfile::tempdir().expect("dir"));
        let (home, repo) = (dirs[0].path(), dirs[1].path());
        let device = pair_device(lab, person, home, project, repo);
        let mut cmd = tokio::process::Command::new(env!("CARGO_BIN_EXE_rag-mcp"));
        cmd.args(["--binding", &device])
            .env("RAG_BRIDGE_HOME", home)
            .env("CLAUDE_PROJECT_DIR", repo)
            .current_dir(std::env::temp_dir());
        let stdio = lab.rt.block_on(async {
            let (transport, _) = TokioChildProcess::builder(cmd)
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn rag-mcp");
            ().serve(transport).await.expect("stdio handshake")
        });
        let client = allowed(person, project, CLAUDE);
        lab.idp.sign_in(subject);
        let (http, _) = lab.connect(project, CLAUDE, ClientLifecycleMode::Initialize);
        Self {
            lab,
            stdio,
            http,
            device,
            client,
            _dirs: dirs,
        }
    }

    /// One call on one of the two, and how many bytes came back.
    pub fn one(&self, client: &McpClient, tool: &str, args: &Value) -> (Answer, usize) {
        match self.lab.call(client, tool, args.clone()) {
            Ok(result) => {
                let bytes = serde_json::to_string(&result).expect("json").len();
                (result_json(&result), bytes)
            }
            Err(ServiceError::McpError(error)) => (
                (
                    json!({ "rpc": error.code.0, "message": error.message }),
                    true,
                ),
                0,
            ),
            Err(error) => ((json!({ "transport": error.to_string() }), true), 0),
        }
    }

    /// Calls the tool on both and returns the one answer they gave.
    pub fn both(&self, tool: &str, args: &Value) -> (Answer, usize) {
        let (a, bytes_a) = self.one(&self.stdio, tool, args);
        let (b, bytes_b) = self.one(&self.http, tool, args);
        assert_eq!(a, b, "{tool} {args}: stdio, then HTTPS");
        assert!(
            bytes_a.abs_diff(bytes_b) <= 8,
            "{tool} {args}: {bytes_a} and {bytes_b} bytes"
        );
        (a, bytes_a)
    }

    pub fn ok(&self, tool: &str, args: Value) -> Value {
        let ((value, error), _) = self.both(tool, &args);
        assert!(!error, "{tool} {args}: {value}");
        value
    }

    pub fn refused(&self, tool: &str, args: Value, code: &str) -> Value {
        let ((value, error), _) = self.both(tool, &args);
        assert!(error, "{tool} {args} should fail: {value}");
        assert_eq!(value["error"]["code"], code, "{tool} {args}: {value}");
        value
    }

    pub fn search(&self, query: &str, k: u32) -> Value {
        self.ok("search_knowledge", json!({ "query": query, "k": k }))
    }

    pub fn close(self) {
        for client in [self.stdio, self.http] {
            self.lab.rt.block_on(client.cancel()).expect("close");
        }
    }
}

pub fn docs(value: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for hit in value["hits"].as_array().expect("hits") {
        let doc = hit["doc_id"].as_str().expect("doc").to_owned();
        if !out.contains(&doc) {
            out.push(doc);
        }
    }
    out
}

// ------------------------------------------------------------ documents ----

/// Publishes a document and shares it with both cloud channels.
pub fn shared(who: &Browser<'_>, project: &str, path: &str, text: &str) -> String {
    let doc = create(who, project, path, text);
    share(who, project, Some(&doc), &BOTH);
    doc
}

/// Creates a document that stays a draft; returns its id and its draft's.
pub fn drafted(who: &Browser<'_>, project: &str, path: &str, text: &str) -> (String, String) {
    let body = json!({ "path": path, "content": text }).to_string();
    let at = format!("/api/v1/projects/{project}/documents");
    let made = ok(who.request("POST", &at, Some(&body)), 201);
    let id = |of: &str| made[of]["id"].as_str().expect("id").to_owned();
    (id("document"), id("draft"))
}

pub fn withdraw(who: &Browser<'_>, project: &str, doc: &str) {
    let path = format!("/api/v1/projects/{project}/documents/{doc}");
    let etag = who.request("GET", &path, None);
    let etag = etag.header("etag").expect("etag").to_owned();
    let reply = who.request_with(
        "POST",
        &format!("{path}/withdraw"),
        &[("If-Match", &etag)],
        Some(&json!({ "reason": "lab: thu hồi" }).to_string()),
    );
    if let Some(job) = ok(reply, 200)["job"]["id"].as_str() {
        mcp_lab::wait_job(who, &format!("/api/v1/projects/{project}/jobs/{job}"));
    }
}

// ------------------------------------------------------------- profiles ----

/// Adds a person to a project as an editor and signs them in.
pub fn editor<'a>(lab: &'a Lab, t: &mcp_lab::Team<'a>, login: &str) -> Browser<'a> {
    let body = json!({
        "login": login,
        "display_name": login,
        "password": mcp_lab::PASSWORD,
        "hub_operator": false
    });
    ok(
        t.op.request("POST", "/api/v1/users", Some(&body.to_string())),
        201,
    );
    let body = json!({ "login": login, "role": "editor" }).to_string();
    let path = format!("/api/v1/projects/{}/members", t.p1);
    ok(t.admin1.request("POST", &path, Some(&body)), 201);
    lab.signed_in(login)
}

/// The body of a proposal; `more` adds or replaces fields.
pub fn rule(code: &str, from: &str, more: Value) -> Value {
    let mut body = json!({
        "kind": "business",
        "code": code,
        "scope": "payments",
        "source": "Biên bản 12/2026",
        "effective_from": from,
    });
    for (key, value) in more.as_object().expect("object") {
        body[key] = value.clone();
    }
    body
}

fn with_tag(
    who: &Browser<'_>,
    project: &str,
    doc: &str,
    send: (&str, &str),
    body: &Value,
) -> Reply {
    let path = format!("/api/v1/projects/{project}/documents/{doc}/profile");
    let seen = ok(who.request("GET", &path, None), 200);
    let tag = format!("\"{}\"", seen["etag"].as_str().expect("etag"));
    who.request_with(
        send.0,
        &format!("{path}{}", send.1),
        &[("If-Match", &tag)],
        Some(&body.to_string()),
    )
}

/// Proposes a profile the way the screen does.
pub fn propose(who: &Browser<'_>, project: &str, doc: &str, body: &Value) -> Reply {
    with_tag(who, project, doc, ("PUT", ""), body)
}

pub fn approve(who: &Browser<'_>, project: &str, doc: &str) -> Reply {
    let yes = json!({ "decision": "approve" });
    with_tag(who, project, doc, ("POST", "/decision"), &yes)
}
