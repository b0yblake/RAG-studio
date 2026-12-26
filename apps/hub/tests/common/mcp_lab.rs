//! A Hub on the `lan` profile that trusts the lab identity provider
//! ([`crate::idp`]), two teams with one project each, and MCP clients for
//! it: raw JSON-RPC over HTTPS, and the rmcp SDK signing in with PKCE.
//! Loopback only; certificates and accounts live for one test.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rag_auth::oauth::Client;
use rag_core::data_root::DataRoot;
use rag_hub::mcp_routes::OAuth;
use rag_hub::runtime::{LanSettings, NetProfile};
use rag_hub::site::{PublicOrigin, parse_subnets};
use rag_hub::tls::{self, TlsFiles};
use rag_hub::{Hub, HubConfig, RunningHub};
use rag_mcp_http::issuer::{Issuer, Timing};
use rag_store::{DataRootLock, Store};
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::{ClientLifecycleMode, RunningService, ServiceError};
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::auth::{
    AuthClient, AuthorizationManager, AuthorizationRequest, AuthorizationSession,
};
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::{RoleClient, serve_client_with_lifecycle};
use serde_json::{Value, json};

use crate::common::pki::LabCa;
use crate::common::{self, Browser, Reply, Tls, send, tls_client};
use crate::idp::Idp;

pub const PASSWORD: &str = "lab only passphrase 0001";
pub const HOST: &str = "127.0.0.1";
/// The two AI clients of the lab Hub and where they receive codes.
pub const CHATGPT: &str = "lab-chatgpt";
pub const CLAUDE: &str = "lab-claude";
pub const REDIRECT: &str = "https://client.lab.test/callback";
/// The lab people at the identity provider.
pub const SUB_B: &str = "idp|reader-b";
pub const SUB_C: &str = "idp|reader-c";

pub const P1_TEXT: &str = "# Đối soát\n\n## Nội bộ\nALPHA731 được xử lý sau 24 giờ.\n";
pub const P2_TEXT: &str = "# Đối soát\n\n## Liên ngân hàng\nBRAVO942 được xử lý sau 10 phút.\n";

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .expect("probe")
        .local_addr()
        .expect("addr")
        .port()
}

pub struct Lab {
    dir: tempfile::TempDir,
    pub root: DataRoot,
    pub rt: tokio::runtime::Runtime,
    pub hub: Option<RunningHub>,
    pub addr: SocketAddr,
    pub ca_pem: String,
    pub tls: Arc<Tls>,
    pub idp: Idp,
}

impl Drop for Lab {
    fn drop(&mut self) {
        if let Some(hub) = self.hub.take() {
            let _ = self.rt.block_on(hub.shutdown());
        }
    }
}

type Prepare<'a> = Box<dyn FnOnce(&Store) + 'a>;

/// What a lab differs in.
#[derive(Default)]
pub struct Setup<'a> {
    pub timing: Timing,
    /// Trust another CA than the one the provider's certificate is from.
    pub other_ca: bool,
    /// Changes the store before the Hub starts (a model row, for example).
    pub prepare: Option<Prepare<'a>>,
}

impl Lab {
    pub fn new(setup: Setup<'_>) -> Self {
        // reqwest without a built-in provider uses the process default.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let dir = tempfile::tempdir().expect("tempdir");
        let ca = LabCa::new("RAG Studio lab CA");
        let leaf = ca.leaf(&[HOST], false);
        let file = |name: &str, text: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, text).expect("write lab file");
            path
        };
        let (ca_file, cert_file, key_file) = (
            file("ca.pem", &ca.pem()),
            file("server.pem", &leaf.cert_pem),
            file("server.key", &leaf.key_pem),
        );
        let root = common::data_root(dir.path());
        rag_hub::admin::create_operator(&root, "operator", "Operator", PASSWORD).expect("operator");
        if let Some(prepare) = setup.prepare {
            let lock = DataRootLock::acquire(&root).expect("lock");
            let store = Store::open(&root, &lock).expect("store");
            prepare(&store);
            store.shutdown(Duration::from_secs(10)).expect("shutdown");
        }
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("runtime");
        let idp = Idp::start(&rt, &ca);
        for client in [CHATGPT, CLAUDE] {
            idp.register(client, REDIRECT);
        }
        let port = free_port();
        let trusted = if setup.other_ca {
            file("other-ca.pem", &LabCa::new("Unrelated CA").pem())
        } else {
            ca_file.clone()
        };
        let client = |id: &str, channel: &'static str, label: &'static str| Client {
            id: id.to_owned(),
            channel,
            label,
        };
        let files = TlsFiles {
            cert: &cert_file,
            key: &key_file,
            ca: &ca_file,
        };
        let settings = LanSettings {
            tls: tls::load(&files, HOST).expect("tls"),
            origin: PublicOrigin::parse(&format!("https://{HOST}:{port}")).expect("origin"),
            subnets: parse_subnets(&["127.0.0.0/8".to_owned()]).expect("subnets"),
            oauth: Some(Arc::new(OAuth {
                issuer: Issuer::new(idp.url(), &trusted, setup.timing).expect("issuer"),
                clients: vec![
                    client(CHATGPT, "chatgpt", "ChatGPT"),
                    client(CLAUDE, "claude_cloud", "Claude"),
                ],
            })),
        };
        let addr: SocketAddr = format!("127.0.0.1:{port}").parse().expect("addr");
        let config = HubConfig {
            data_root: root.clone(),
            bind: addr,
            web_dir: None,
            net: NetProfile::Lan(Arc::new(settings)),
        };
        let hub = rt.block_on(Hub::start(config)).expect("hub");
        let ca_pem = ca.pem();
        let lab = Self {
            dir,
            root,
            rt,
            hub: Some(hub),
            addr,
            tls: Arc::new(tls_client(&ca_pem, HOST)),
            ca_pem,
            idp,
        };
        let started = Instant::now();
        while lab.get("/readyz", &[]).status != 200 {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "hub never became ready"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        lab
    }

    pub fn dir(&self) -> &Path {
        self.dir.path()
    }

    pub fn state(&self) -> &rag_hub::server::AppState {
        self.hub.as_ref().expect("hub").state()
    }

    pub fn store(&self) -> Arc<Store> {
        self.state().store().expect("store")
    }

    pub fn host(&self) -> String {
        self.addr.to_string()
    }

    pub fn url(&self) -> String {
        format!("https://{}", self.addr)
    }

    /// The MCP endpoint of a project: its address and a token's audience.
    pub fn mcp_url(&self, project: &str) -> String {
        format!("{}/mcp/projects/{project}", self.url())
    }

    pub fn send(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&str>,
    ) -> Reply {
        send(
            self.addr,
            Some(&self.tls),
            &self.host(),
            method,
            path,
            headers,
            body,
        )
        .expect("request")
    }

    pub fn get(&self, path: &str, headers: &[(&str, &str)]) -> Reply {
        self.send("GET", path, headers, None)
    }

    pub fn browser(&self) -> Browser<'_> {
        Browser {
            addr: self.addr,
            tls: Some(&self.tls),
            host: self.host(),
            origin: self.url(),
            session_cookie: "__Host-rag_session",
            session: None,
            csrf: None,
        }
    }

    pub fn signed_in(&self, login: &str) -> Browser<'_> {
        let mut browser = self.browser();
        let reply = browser.login(login, PASSWORD);
        assert_eq!(reply.status, 200, "login {login}: {}", reply.body);
        browser
    }

    pub fn count(&self, sql: &'static str, arg: &str) -> i64 {
        let arg = arg.to_owned();
        self.store()
            .read(move |conn| Ok(conn.query_row(sql, [arg], |row| row.get(0))?))
            .expect("count")
    }

    /// The refusals the Hub wrote down for `action`, newest last.
    pub fn denials(&self, action: &str) -> Vec<String> {
        let action = action.to_owned();
        self.store()
            .read(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT reason FROM audit WHERE action = ?1 AND result = 'denied' ORDER BY seq",
                )?;
                let rows = stmt.query_map([action], |row| row.get(0))?;
                Ok(rows.collect::<Result<_, _>>()?)
            })
            .expect("denials")
    }

    // ------------------------------------------------------ raw JSON-RPC ----

    /// One JSON-RPC message as an MCP client posts it, with extra headers.
    pub fn post(
        &self,
        project: &str,
        token: Option<&str>,
        extra: &[(&str, &str)],
        message: &Value,
    ) -> Reply {
        let auth = token.map(|token| format!("Bearer {token}"));
        let mut headers = vec![("Accept", "application/json, text/event-stream")];
        headers.extend(auth.as_deref().map(|value| ("Authorization", value)));
        headers.extend_from_slice(extra);
        self.send(
            "POST",
            &format!("/mcp/projects/{project}"),
            &headers,
            Some(&message.to_string()),
        )
    }

    /// A tool call without any SDK; returns the tool's JSON and `isError`.
    pub fn tool(&self, project: &str, token: &str, tool: &str, args: Value) -> (Value, bool) {
        let reply = self.post(project, Some(token), &[], &tool_call(tool, args));
        assert_eq!(reply.status, 200, "{tool}: {}", reply.body);
        tool_json(&reply)
    }

    // -------------------------------------------------------- SDK client ----

    pub fn http_client(&self) -> reqwest::Client {
        let ca = reqwest::Certificate::from_pem(self.ca_pem.as_bytes()).expect("ca");
        reqwest::Client::builder()
            .tls_certs_only([ca])
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(Duration::from_secs(30))
            .build()
            .expect("client")
    }

    /// The client's part of signing in: an anonymous request is challenged,
    /// the challenge leads to the metadata and the provider, the person's
    /// browser visits the sign-in page, and the code becomes a token.
    pub async fn sign_in(
        &self,
        project: &str,
        client_id: &str,
    ) -> Result<AuthClient<reqwest::Client>, String> {
        let text = |error: &dyn std::fmt::Display| error.to_string();
        let http = self.http_client();
        let url = self.mcp_url(project);
        let asked = http
            .post(&url)
            .header("accept", "application/json, text/event-stream")
            .json(&list_tools())
            .send()
            .await
            .map_err(|e| text(&e))?;
        if asked.status() != 401 {
            return Err(format!("not challenged: HTTP {}", asked.status()));
        }
        let challenge = asked
            .headers()
            .get("www-authenticate")
            .and_then(|value| value.to_str().ok())
            .ok_or("no challenge")?
            .to_owned();
        let mut manager = AuthorizationManager::new(url.as_str())
            .await
            .map_err(|e| text(&e))?;
        manager.with_client(http.clone()).map_err(|e| text(&e))?;
        let found = manager
            .resolve_metadata_from_challenge(Some(&challenge))
            .await
            .map_err(|e| text(&e))?;
        if !found.source.is_discovered() {
            return Err("the metadata was not discovered".to_owned());
        }
        manager.set_metadata(found.metadata);
        let request = AuthorizationRequest::new(REDIRECT)
            .with_preregistered_client(client_id)
            .with_challenge(&challenge);
        let session = AuthorizationSession::new(manager, request)
            .await
            .map_err(|(_, e)| text(&e))?;
        let visited = http
            .get(session.get_authorization_url())
            .send()
            .await
            .map_err(|e| text(&e))?;
        let back = visited
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let Some(back) = back else {
            return Err(visited.text().await.map_err(|e| text(&e))?);
        };
        session
            .handle_callback_url(&back)
            .await
            .map_err(|e| text(&e))?;
        Ok(AuthClient::new(http, session.auth_manager))
    }

    /// Signs in as whoever the provider sees and opens the MCP connection.
    pub fn connect(
        &self,
        project: &str,
        client_id: &str,
        lifecycle: ClientLifecycleMode,
    ) -> (McpClient, AuthClient<reqwest::Client>) {
        self.rt.block_on(async {
            let auth = self.sign_in(project, client_id).await.expect("sign in");
            let client = self
                .open(project, auth.clone(), lifecycle)
                .await
                .expect("handshake");
            (client, auth)
        })
    }

    pub async fn open(
        &self,
        project: &str,
        auth: AuthClient<reqwest::Client>,
        lifecycle: ClientLifecycleMode,
    ) -> Result<McpClient, String> {
        let transport = StreamableHttpClientTransport::with_client(
            auth,
            StreamableHttpClientTransportConfig::with_uri(self.mcp_url(project)),
        );
        serve_client_with_lifecycle((), transport, lifecycle)
            .await
            .map_err(|error| error.to_string())
    }

    pub fn call(
        &self,
        client: &McpClient,
        tool: &str,
        args: Value,
    ) -> Result<CallToolResult, ServiceError> {
        let Value::Object(args) = args else {
            panic!("arguments must be an object")
        };
        self.rt.block_on(
            client
                .peer()
                .call_tool(CallToolRequestParams::new(tool.to_owned()).with_arguments(args)),
        )
    }
}

pub type McpClient = RunningService<RoleClient, ()>;

pub fn list_tools() -> Value {
    json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })
}

pub fn tool_call(tool: &str, args: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": 7,
        "method": "tools/call",
        "params": { "name": tool, "arguments": args },
    })
}

/// The tool's own JSON out of a JSON-RPC reply, and `isError`.
pub fn tool_json(reply: &Reply) -> (Value, bool) {
    let result = &reply.json()["result"];
    let content = result["content"].as_array().expect("content");
    assert_eq!(content.len(), 1, "one text block: {}", reply.body);
    let text = content[0]["text"].as_str().expect("text");
    (
        serde_json::from_str(text).expect("tool text is JSON"),
        result["isError"] == true,
    )
}

/// The same for a result the SDK read.
pub fn result_json(result: &CallToolResult) -> (Value, bool) {
    assert_eq!(result.content.len(), 1, "one text block");
    let text = &result.content[0].as_text().expect("text").text;
    (
        serde_json::from_str(text).expect("tool text is JSON"),
        result.is_error == Some(true),
    )
}

// -------------------------------------------------------------- people ----

/// admin1 runs P1, admin2 runs P2; reader B reads P1, reader C reads P2.
/// Both projects opened both cloud channels and share their one document
/// with them, and both readers are linked to a person at the provider. No
/// client is allowed yet.
pub struct Team<'a> {
    pub op: Browser<'a>,
    pub admin1: Browser<'a>,
    pub admin2: Browser<'a>,
    pub reader_b: Browser<'a>,
    pub reader_c: Browser<'a>,
    pub ids: BTreeMap<&'static str, String>,
    pub p1: String,
    pub p2: String,
    pub doc1: String,
    pub doc2: String,
}

pub fn ok(reply: Reply, status: u16) -> Value {
    assert_eq!(reply.status, status, "{}", reply.body);
    reply.json()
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
    let path = format!("/api/v1/projects/{project}/documents/{doc}");
    let meta = who.request("GET", &path, None);
    let etag = meta.header("etag").expect("etag").to_owned();
    let base = ok(meta, 200)["document"]["head"]["revision_id"].clone();
    let key = format!("test-{}", uuid::Uuid::new_v4());
    let body = json!({ "draft_id": draft, "base_revision_id": base }).to_string();
    let reply = who.request_with(
        "POST",
        &format!("{path}/publish"),
        &[("If-Match", &etag), ("Idempotency-Key", &key)],
        Some(&body),
    );
    assert_eq!(reply.status, 202, "{}", reply.body);
    wait_job(who, reply.header("location").expect("location"));
}

pub fn create(who: &Browser<'_>, project: &str, path: &str, text: &str) -> String {
    let body = json!({ "path": path, "content": text }).to_string();
    let at = format!("/api/v1/projects/{project}/documents");
    let made = ok(who.request("POST", &at, Some(&body)), 201);
    let doc = made["document"]["id"].as_str().expect("id").to_owned();
    publish(
        who,
        project,
        &doc,
        made["draft"]["id"].as_str().expect("id"),
    );
    doc
}

pub fn revise(who: &Browser<'_>, project: &str, doc: &str, text: &str) {
    let at = format!("/api/v1/projects/{project}/documents/{doc}/drafts");
    let body = json!({ "content": text }).to_string();
    let made = ok(who.request("POST", &at, Some(&body)), 201);
    publish(who, project, doc, made["draft"]["id"].as_str().expect("id"));
}

/// Opens the project's cloud channels (`doc`: shares that document).
pub fn share(who: &Browser<'_>, project: &str, doc: Option<&str>, channels: &[&str]) {
    let doc = doc
        .map(|doc| format!("/documents/{doc}"))
        .unwrap_or_default();
    let reply = who.request(
        "PUT",
        &format!("/api/v1/projects/{project}{doc}/channels"),
        Some(&json!({ "channels": channels }).to_string()),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
}

pub fn link(op: &Browser<'_>, user: &str, subject: Option<&str>) -> Reply {
    op.request(
        "PUT",
        &format!("/api/v1/users/{user}/identity"),
        Some(&json!({ "subject": subject }).to_string()),
    )
}

pub fn allow(who: &Browser<'_>, project: &str, client: &str) -> Reply {
    who.request(
        "POST",
        &format!("/api/v1/projects/{project}/mcp-clients"),
        Some(&json!({ "client": client }).to_string()),
    )
}

/// Allows a client and returns the permission's id.
pub fn allowed(who: &Browser<'_>, project: &str, client: &str) -> String {
    ok(allow(who, project, client), 201)["binding"]["id"]
        .as_str()
        .expect("binding")
        .to_owned()
}

pub fn team(lab: &Lab) -> Team<'_> {
    let op = lab.signed_in("operator");
    let mut ids = BTreeMap::new();
    for login in ["admin1", "admin2", "readerb", "readerc"] {
        let body = json!({ "login": login, "display_name": login, "password": PASSWORD });
        let made = ok(
            op.request("POST", "/api/v1/users", Some(&body.to_string())),
            201,
        );
        ids.insert(login, made["user"]["id"].as_str().expect("id").to_owned());
    }
    let project = |admin: &str| {
        let body = json!({ "name": "Payments", "admin_user_id": ids[admin] }).to_string();
        ok(op.request("POST", "/api/v1/projects", Some(&body)), 201)["project"]["id"]
            .as_str()
            .expect("id")
            .to_owned()
    };
    let (p1, p2) = (project("admin1"), project("admin2"));
    let (admin1, admin2) = (lab.signed_in("admin1"), lab.signed_in("admin2"));
    let both = ["chatgpt", "claude_cloud"];
    let mut docs = Vec::new();
    for (admin, project, reader, text) in [
        (&admin1, &p1, "readerb", P1_TEXT),
        (&admin2, &p2, "readerc", P2_TEXT),
    ] {
        let body = json!({ "login": reader, "role": "reader" }).to_string();
        let at = format!("/api/v1/projects/{project}/members");
        ok(admin.request("POST", &at, Some(&body)), 201);
        let doc = create(admin, project, "business/payment.md", text);
        share(admin, project, None, &both);
        share(admin, project, Some(&doc), &both);
        docs.push(doc);
    }
    for (user, subject) in [("readerb", SUB_B), ("readerc", SUB_C)] {
        ok(link(&op, &ids[user], Some(subject)), 200);
    }
    let doc2 = docs.pop().expect("doc2");
    let doc1 = docs.pop().expect("doc1");
    Team {
        reader_b: lab.signed_in("readerb"),
        reader_c: lab.signed_in("readerc"),
        op,
        admin1,
        admin2,
        ids,
        p1,
        p2,
        doc1,
        doc2,
    }
}
