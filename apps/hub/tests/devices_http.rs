//! L05 over real HTTP on loopback: a device paired with one person, one
//! project and one channel; one-time codes that fail when wrong, expired,
//! used or for another project; read-only device credentials refused on
//! every endpoint but status, search and chunks of their project; refresh
//! rotation and reuse detection; revoking one device leaves the others; two
//! people, two devices, two projects across a restart; cloud channels that
//! need both the project and the document (K03, K07). Lab accounts and
//! fixture text only; the Hub clock is fixed where lifetimes matter.

mod common;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{Browser, Reply};
use rag_documents::{rules, sha256_hex};
use rag_hub::runtime::NetProfile;
use rag_hub::{Hub, HubConfig, RunningHub};
use rag_store::StoreError;
use serde_json::{Value, json};

const PASSWORD: &str = "lab only passphrase 0001";
const T0: &str = "2026-06-01T00:00:00Z";
const P1_TEXT: &str = "# Đối soát\n\n## Nội bộ\nALPHA731 được xử lý sau 24 giờ.\n";
const P2_TEXT: &str = "# Đối soát\n\n## Liên ngân hàng\nBRAVO942 được xử lý sau 10 phút.\n";

// ------------------------------------------------------------------ lab ----

struct Lab {
    dir: tempfile::TempDir,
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

fn start(rt: &tokio::runtime::Runtime, root: &rag_core::data_root::DataRoot) -> RunningHub {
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
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = common::data_root(dir.path());
        rag_hub::admin::create_operator(&root, "operator", "Operator", PASSWORD).expect("operator");
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("runtime");
        let hub = start(&rt, &root);
        let addr = hub.local_addr();
        Self {
            dir,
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

    /// Stops the Hub and starts it again on the same data root (a new port:
    /// people sign in again; devices keep their tokens).
    fn restart(&mut self) {
        self.stop();
        let hub = start(&self.rt, &self.root);
        self.addr = hub.local_addr();
        self.hub = Some(hub);
    }

    /// Fixes the Hub clock for code, token and binding lifetimes.
    fn clock(&self, utc: Option<&str>) {
        self.hub.as_ref().expect("hub").state().set_test_clock(utc);
    }

    fn signed_in(&self, login: &str) -> Browser<'static> {
        let mut browser = Browser::dev(self.addr);
        let reply = browser.login(login, PASSWORD);
        assert_eq!(reply.status, 200, "login {login}: {}", reply.body);
        browser
    }

    fn count(&self, sql: &str) -> i64 {
        self.hub
            .as_ref()
            .expect("hub")
            .state()
            .store()
            .expect("store ready")
            .read(|conn| {
                conn.query_row(sql, [], |row| row.get(0))
                    .map_err(StoreError::from)
            })
            .expect("count")
    }
}

/// Operator; admin1 runs P1, admin2 runs P2; editor A edits both; reader B
/// reads P1, reader C reads P2. One published document in each project.
struct Team {
    lab: Lab,
    op: Browser<'static>,
    admin1: Browser<'static>,
    admin2: Browser<'static>,
    editor_a: Browser<'static>,
    reader_b: Browser<'static>,
    reader_c: Browser<'static>,
    p1: String,
    p2: String,
    doc1: String,
    doc2: String,
}

fn team() -> Team {
    let lab = Lab::new();
    let op = lab.signed_in("operator");
    let mut ids = std::collections::HashMap::new();
    for login in ["admin1", "admin2", "editora", "readerb", "readerc"] {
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
    for (admin, project, login, role) in [
        (&admin1, &p1, "editora", "editor"),
        (&admin1, &p1, "readerb", "reader"),
        (&admin2, &p2, "editora", "editor"),
        (&admin2, &p2, "readerc", "reader"),
    ] {
        let body = json!({ "login": login, "role": role }).to_string();
        let reply = admin.request(
            "POST",
            &format!("/api/v1/projects/{project}/members"),
            Some(&body),
        );
        assert_eq!(reply.status, 201, "member {login}: {}", reply.body);
    }
    let doc1 = create_and_publish(&admin1, &p1, "business/payment.md", P1_TEXT);
    let doc2 = create_and_publish(&admin2, &p2, "business/payment.md", P2_TEXT);
    Team {
        editor_a: lab.signed_in("editora"),
        reader_b: lab.signed_in("readerb"),
        reader_c: lab.signed_in("readerc"),
        lab,
        op,
        admin1,
        admin2,
        p1,
        p2,
        doc1,
        doc2,
    }
}

fn create_and_publish(who: &Browser<'_>, project: &str, path: &str, text: &str) -> String {
    let body = json!({ "path": path, "content": text }).to_string();
    let reply = who.request(
        "POST",
        &format!("/api/v1/projects/{project}/documents"),
        Some(&body),
    );
    assert_eq!(reply.status, 201, "{}", reply.body);
    let doc = reply.json()["document"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let draft = reply.json()["draft"]["id"].as_str().expect("id").to_owned();
    publish(who, project, &doc, &draft);
    doc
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
    let location = reply.header("location").expect("location").to_owned();
    let started = Instant::now();
    loop {
        let job = who.request("GET", &location, None).json()["job"].clone();
        match job["state"].as_str() {
            Some("queued" | "indexing" | "validating") => {}
            Some("published") => return,
            _ => panic!("job failed: {job}"),
        }
        assert!(started.elapsed() < Duration::from_secs(20), "job stuck");
        std::thread::sleep(Duration::from_millis(20));
    }
}

// --------------------------------------------------------------- device ----

/// What the bridge on machine B keeps for one binding.
struct Device {
    access: String,
    refresh: String,
    binding: String,
}

fn new_secret() -> String {
    format!(
        "{:032x}{:032x}",
        uuid::Uuid::new_v4().as_u128(),
        uuid::Uuid::new_v4().as_u128()
    )
}

/// A request as a device sends it: no cookie, no `Origin`, the credential
/// only in the `Authorization` header and secrets only in the body.
fn call(
    addr: SocketAddr,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<&Value>,
) -> Reply {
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

fn issue(person: &Browser<'_>, project: &str, channel: &str, label: &str) -> Reply {
    let body = json!({ "project_id": project, "channel": channel, "device_label": label });
    person.request("POST", "/api/v1/pairings", Some(&body.to_string()))
}

fn issued_code(reply: &Reply) -> (String, String) {
    assert_eq!(reply.status, 201, "{}", reply.body);
    let pairing = &reply.json()["pairing"];
    (
        pairing["id"].as_str().expect("id").to_owned(),
        pairing["code"].as_str().expect("code").to_owned(),
    )
}

fn claim(addr: SocketAddr, code: &str, project: &str, name: &str, secret: &str) -> Reply {
    let body = json!({
        "code": code,
        "project_id": project,
        "device_name": name,
        "claim_challenge": sha256_hex(secret.as_bytes()),
    });
    call(addr, "POST", "/api/v1/pairings/claim", None, Some(&body))
}

fn redeem(addr: SocketAddr, pairing: &str, secret: &str) -> Reply {
    call(
        addr,
        "POST",
        &format!("/api/v1/pairings/{pairing}/redeem"),
        None,
        Some(&json!({ "claim_secret": secret })),
    )
}

fn confirm(person: &Browser<'_>, pairing: &str, project: &str) -> Reply {
    person.request(
        "POST",
        &format!("/api/v1/pairings/{pairing}/confirm"),
        Some(&json!({ "project_id": project }).to_string()),
    )
}

fn pairing_state(person: &Browser<'_>, pairing: &str) -> String {
    let reply = person.request("GET", &format!("/api/v1/pairings/{pairing}"), None);
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply.json()["pairing"]["state"]
        .as_str()
        .expect("state")
        .to_owned()
}

/// The whole pairing: code, claim, pending, confirmation, credential.
fn pair(
    addr: SocketAddr,
    person: &Browser<'_>,
    project: &str,
    channel: &str,
    name: &str,
) -> Device {
    let (id, code) = issued_code(&issue(person, project, channel, name));
    let secret = new_secret();
    let claimed = claim(addr, &code, project, name, &secret);
    assert_eq!(claimed.status, 200, "{}", claimed.body);
    assert_eq!(redeem(addr, &id, &secret).status, 202);
    let confirmed = confirm(person, &id, project);
    assert_eq!(confirmed.status, 201, "{}", confirmed.body);
    let issued = redeem(addr, &id, &secret);
    assert_eq!(issued.status, 200, "{}", issued.body);
    let body = issued.json();
    Device {
        access: body["access_token"].as_str().expect("access").to_owned(),
        refresh: body["refresh_token"].as_str().expect("refresh").to_owned(),
        binding: body["binding_id"].as_str().expect("binding").to_owned(),
    }
}

fn status_path(project: &str) -> String {
    format!("/api/v1/projects/{project}/status")
}

fn search_path(project: &str) -> String {
    format!("/api/v1/projects/{project}/search")
}

fn device_status(addr: SocketAddr, project: &str, device: &Device) -> Reply {
    call(
        addr,
        "GET",
        &status_path(project),
        Some(&device.access),
        None,
    )
}

fn device_search(addr: SocketAddr, project: &str, token: &str, query: &str) -> Reply {
    call(
        addr,
        "POST",
        &search_path(project),
        Some(token),
        Some(&json!({ "query": query })),
    )
}

fn refresh(addr: SocketAddr, token: &str) -> Reply {
    call(
        addr,
        "POST",
        "/api/v1/device/token",
        None,
        Some(&json!({ "refresh_token": token })),
    )
}

fn hit_paths(reply: &Reply) -> Vec<String> {
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply.json()["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| hit["path"].as_str().expect("path").to_owned())
        .collect()
}

fn assert_refused(reply: &Reply, status: u16, code: &str, what: &str) {
    assert_eq!(reply.status, status, "{what}: {}", reply.body);
    assert_eq!(reply.code(), code, "{what}");
}

/// Every file under `dir` whose bytes contain `needle`.
fn files_containing(dir: &Path, needle: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        for entry in std::fs::read_dir(&next).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(bytes) = std::fs::read(&path)
                && bytes
                    .windows(needle.len())
                    .any(|window| window == needle.as_bytes())
            {
                found.push(path);
            }
        }
    }
    found
}

// ---------------------------------------------------------------- tests ----

#[test]
fn a_confirmed_device_gets_a_read_only_credential_and_the_hub_keeps_no_secret() {
    let mut t = team();
    let addr = t.lab.addr;

    // The Connections screen asks for a code: one project, one channel, one
    // device label; it shows the Hub address the device must use.
    let issued = issue(&t.editor_a, &t.p1, "internal", "Laptop B");
    let (id, code) = issued_code(&issued);
    let pairing = &issued.json()["pairing"];
    assert_eq!(code.len(), 11);
    assert!(code.chars().enumerate().all(|(i, c)| if i == 5 {
        c == '-'
    } else {
        c.is_ascii_digit() || c.is_ascii_uppercase()
    }));
    assert_eq!(pairing["state"], "issued");
    assert_eq!(pairing["channel"], "internal");
    assert!(
        pairing["hub_url"]
            .as_str()
            .is_some_and(|url| url.starts_with("http"))
    );
    let shown = t
        .editor_a
        .request("GET", &format!("/api/v1/pairings/{id}"), None);
    assert_eq!(shown.json()["pairing"]["state"], "issued");
    assert!(
        !shown.body.contains(&code),
        "the code is shown only once: {}",
        shown.body
    );
    // Someone else cannot see it.
    assert_refused(
        &t.reader_b
            .request("GET", &format!("/api/v1/pairings/{id}"), None),
        404,
        "not_found",
        "other person",
    );

    // The device types the code (any case, any separator) and keeps a
    // secret of which it sends only the SHA-256.
    let secret = new_secret();
    let typed = code.to_lowercase().replace('-', " ");
    let claimed = claim(addr, &typed, &t.p1, "B-PC", &secret);
    assert_eq!(claimed.status, 200, "{}", claimed.body);
    assert_eq!(claimed.json()["pairing"]["id"], id.as_str());
    // Not confirmed yet: wait and ask again.
    let pending = redeem(addr, &id, &secret);
    assert_eq!(pending.status, 202, "{}", pending.body);
    assert_eq!(pending.json()["status"], "pending");
    assert_eq!(pending.header("retry-after"), Some("2"));

    // The person sees which device claimed the code, from where, and
    // confirms; nobody else can.
    let shown = t
        .editor_a
        .request("GET", &format!("/api/v1/pairings/{id}"), None)
        .json();
    assert_eq!(shown["pairing"]["state"], "claimed");
    assert_eq!(shown["pairing"]["device_name"], "B-PC");
    assert_eq!(shown["pairing"]["claim_peer"], "127.0.0.1");
    assert_refused(
        &confirm(&t.reader_b, &id, &t.p1),
        404,
        "not_found",
        "other confirms",
    );
    let confirmed = confirm(&t.editor_a, &id, &t.p1);
    assert_eq!(confirmed.status, 201, "{}", confirmed.body);
    let binding = confirmed.json()["binding"].clone();
    assert_eq!(binding["status"], "pending");
    assert_eq!(binding["project_name"], "Payments");

    // A wrong secret gets nothing; the right one gets the credential once.
    assert_refused(
        &redeem(addr, &id, &new_secret()),
        400,
        "invalid_claim",
        "wrong secret",
    );
    let issued = redeem(addr, &id, &secret);
    assert_eq!(issued.status, 200, "{}", issued.body);
    let credential = issued.json();
    assert_eq!(credential["token_type"], "Bearer");
    assert_eq!(credential["project_id"], t.p1.as_str());
    assert_eq!(credential["channel"], "internal");
    let access = credential["access_token"]
        .as_str()
        .expect("access")
        .to_owned();
    let refresh_token = credential["refresh_token"]
        .as_str()
        .expect("refresh")
        .to_owned();
    assert!(access.starts_with("rgd_a_") && refresh_token.starts_with("rgd_r_"));
    assert_refused(
        &redeem(addr, &id, &secret),
        409,
        "pairing_closed",
        "second redeem",
    );
    assert_eq!(pairing_state(&t.editor_a, &id), "completed");
    let listed = t.editor_a.request("GET", "/api/v1/bindings", None).json();
    assert_eq!(listed["bindings"][0]["status"], "active");
    assert_eq!(listed["bindings"][0]["device_name"], "B-PC");

    // The device reads status, search and a chunk of its project.
    let status = call(addr, "GET", &status_path(&t.p1), Some(&access), None);
    assert_eq!(status.status, 200, "{}", status.body);
    assert_eq!(status.json()["documents"], 1);
    let found = device_search(addr, &t.p1, &access, "ALPHA731");
    assert_eq!(hit_paths(&found), ["business/payment.md"]);
    let hit = found.json()["hits"][0].clone();
    let snapshot = found.json()["snapshot"]
        .as_str()
        .expect("snapshot")
        .to_owned();
    let chunk = call(
        addr,
        "GET",
        &format!(
            "/api/v1/projects/{}/snapshots/{snapshot}/chunks/{}",
            t.p1,
            hit["chunk_id"].as_str().expect("chunk")
        ),
        Some(&access),
        None,
    );
    assert_eq!(chunk.status, 200, "{}", chunk.body);
    assert!(
        chunk.json()["text"]
            .as_str()
            .expect("text")
            .contains("ALPHA731")
    );
    // Answers name no file system path and no credential.
    let root = t.lab.root.path().display().to_string();
    for reply in [&status, &found, &chunk] {
        assert!(!reply.body.contains(&root) && !reply.body.contains("rgd_"));
    }
    // Last use is recorded on the binding.
    assert_eq!(
        t.lab
            .count("SELECT COUNT(*) FROM bindings WHERE last_used_at IS NOT NULL"),
        1
    );

    // The Hub stored verifiers only: neither the code, the claim secret
    // nor the tokens appear in any file of the data root.
    t.lab.stop();
    let normalized = code.replace('-', "");
    for (what, needle) in [
        ("code", code.as_str()),
        ("code", normalized.as_str()),
        ("claim secret", secret.as_str()),
        ("access token", access.as_str()),
        ("refresh token", refresh_token.as_str()),
    ] {
        let files = files_containing(t.lab.dir.path(), needle);
        assert!(files.is_empty(), "{what} found in {files:?}");
    }
}

#[test]
fn wrong_expired_used_and_mismatched_codes_all_fail() {
    let t = team();
    let addr = t.lab.addr;
    t.lab.clock(Some(T0));

    // Unknown and malformed codes.
    for code in ["ZZZZZ-ZZZZZ", "not a code", "", "ABCDE-FGHJK-M"] {
        assert_refused(
            &claim(addr, code, &t.p1, "B-PC", &new_secret()),
            400,
            "invalid_code",
            code,
        );
    }

    // Expired: issued at T0, typed five minutes and one second later.
    let (late, code) = issued_code(&issue(&t.editor_a, &t.p1, "internal", "Late"));
    t.lab.clock(Some("2026-06-01T00:05:01Z"));
    assert_eq!(pairing_state(&t.editor_a, &late), "expired");
    assert_refused(
        &claim(addr, &code, &t.p1, "B-PC", &new_secret()),
        400,
        "invalid_code",
        "expired",
    );

    t.lab.clock(Some("2026-06-01T00:10:00Z"));
    // Used: a code works once, even for the same device.
    let (used, code) = issued_code(&issue(&t.editor_a, &t.p1, "internal", "Used"));
    let secret = new_secret();
    assert_eq!(claim(addr, &code, &t.p1, "B-PC", &secret).status, 200);
    assert_refused(
        &claim(addr, &code, &t.p1, "B-PC", &secret),
        400,
        "invalid_code",
        "used",
    );

    // Another project at claim: refused, and the code is dead for good.
    let (wrong, code) = issued_code(&issue(&t.editor_a, &t.p1, "internal", "Wrong"));
    assert_refused(
        &claim(addr, &code, &t.p2, "B-PC", &new_secret()),
        409,
        "project_mismatch",
        "claim for P2",
    );
    assert_refused(
        &claim(addr, &code, &t.p1, "B-PC", &new_secret()),
        400,
        "invalid_code",
        "after mismatch",
    );
    assert_eq!(pairing_state(&t.editor_a, &wrong), "cancelled");

    // Another project at confirmation: the page shows P2, the pairing is
    // for P1. Cancelled; the device gets nothing.
    let (mixed, code) = issued_code(&issue(&t.editor_a, &t.p1, "internal", "Mixed"));
    let secret_mixed = new_secret();
    assert_eq!(claim(addr, &code, &t.p1, "B-PC", &secret_mixed).status, 200);
    assert_refused(
        &confirm(&t.editor_a, &mixed, &t.p2),
        409,
        "project_mismatch",
        "confirm for P2",
    );
    assert_refused(
        &redeem(addr, &mixed, &secret_mixed),
        409,
        "pairing_closed",
        "redeem after mismatch",
    );
    assert_refused(
        &confirm(&t.editor_a, &mixed, &t.p1),
        409,
        "pairing_closed",
        "confirm again",
    );

    // Nothing to confirm before a device claimed the code.
    let (unclaimed, _) = issued_code(&issue(&t.editor_a, &t.p1, "internal", "Early"));
    assert_refused(
        &confirm(&t.editor_a, &unclaimed, &t.p1),
        409,
        "pairing_not_claimed",
        "unclaimed",
    );

    // At most three open pairings per person...
    let open = issue(&t.editor_a, &t.p1, "internal", "Third");
    assert_eq!(open.status, 201, "{}", open.body);
    let over = issue(&t.editor_a, &t.p1, "internal", "Fourth");
    assert_refused(&over, 429, "rate_limited", "fourth open");
    assert!(over.header("retry-after").is_some());
    // ...and ten per ten minutes.
    for id in [used.as_str(), unclaimed.as_str()] {
        let cancelled = t
            .editor_a
            .request("POST", &format!("/api/v1/pairings/{id}/cancel"), None);
        assert_eq!(cancelled.json()["pairing"]["state"], "cancelled");
    }
    let open_id = issued_code(&open).0;
    assert_eq!(
        t.editor_a
            .request("POST", &format!("/api/v1/pairings/{open_id}/cancel"), None)
            .status,
        200
    );
    let mut issued = 5; // since 00:00:00 (exclusive): used, wrong, mixed, early, third
    loop {
        let reply = issue(&t.editor_a, &t.p1, "internal", "More");
        if issued == 10 {
            assert_refused(&reply, 429, "rate_limited", "eleventh in ten minutes");
            assert_eq!(reply.header("retry-after"), Some("600"));
            break;
        }
        let (id, _) = issued_code(&reply);
        t.editor_a
            .request("POST", &format!("/api/v1/pairings/{id}/cancel"), None);
        issued += 1;
    }

    // Five wrong claim secrets cancel the pairing.
    let (guessed, code) = issued_code(&issue(&t.reader_b, &t.p1, "internal", "Guess"));
    let secret = new_secret();
    assert_eq!(claim(addr, &code, &t.p1, "B-PC", &secret).status, 200);
    for _ in 0..5 {
        assert_refused(
            &redeem(addr, &guessed, &new_secret()),
            400,
            "invalid_claim",
            "guess",
        );
    }
    assert_eq!(pairing_state(&t.reader_b, &guessed), "cancelled");
    assert_refused(
        &redeem(addr, &guessed, &secret),
        409,
        "pairing_closed",
        "right secret too late",
    );

    // Confirmed, but the device comes back after the two-minute window:
    // the pending binding is revoked unused.
    let (slow, code) = issued_code(&issue(&t.reader_b, &t.p1, "internal", "Slow"));
    let secret = new_secret();
    assert_eq!(claim(addr, &code, &t.p1, "B-PC", &secret).status, 200);
    assert_eq!(confirm(&t.reader_b, &slow, &t.p1).status, 201);
    t.lab.clock(Some("2026-06-01T00:12:01Z"));
    assert_refused(
        &redeem(addr, &slow, &secret),
        409,
        "pairing_closed",
        "slow device",
    );
    let listed = t.reader_b.request("GET", "/api/v1/bindings", None).json();
    assert_eq!(listed["bindings"][0]["status"], "revoked");
    assert_eq!(
        t.lab.count("SELECT COUNT(*) FROM tokens"),
        0,
        "no credential was ever issued"
    );

    // Claims are limited per address.
    let mut limited = None;
    for _ in 0..25 {
        let reply = claim(addr, "ZZZZZ-ZZZZZ", &t.p1, "B-PC", &new_secret());
        if reply.status == 429 {
            limited = Some(reply);
            break;
        }
    }
    let limited = limited.expect("claims are limited");
    assert_eq!(limited.code(), "rate_limited");
    assert!(limited.header("retry-after").is_some());

    // Every refusal is audited, without the code.
    for reason in [
        "invalid_code",
        "code_expired",
        "code_used",
        "project_mismatch",
        "invalid_claim",
    ] {
        let sql =
            format!("SELECT COUNT(*) FROM audit WHERE result = 'denied' AND reason = '{reason}'");
        assert!(t.lab.count(&sql) > 0, "{reason} not audited");
    }
}

#[test]
fn a_device_credential_reads_only_status_search_and_chunks_of_its_project() {
    let t = team();
    let addr = t.lab.addr;
    let device = pair(addr, &t.editor_a, &t.p1, "internal", "Laptop B");
    let token = device.access.as_str();

    // Its project: yes, without Origin or CSRF (it is not a browser).
    assert_eq!(device_status(addr, &t.p1, &device).status, 200);
    let found = device_search(addr, &t.p1, token, "ALPHA731");
    assert_eq!(hit_paths(&found), ["business/payment.md"]);

    // Another project, even one the same person edits: not found.
    let p2 = t.p2.as_str();
    assert_refused(
        &device_status(addr, p2, &device),
        404,
        "not_found",
        "status P2",
    );
    assert_refused(
        &device_search(addr, p2, token, "BRAVO942"),
        404,
        "not_found",
        "search P2",
    );
    let snapshot = found.json()["snapshot"]
        .as_str()
        .expect("snapshot")
        .to_owned();
    let chunk_id = found.json()["hits"][0]["chunk_id"]
        .as_str()
        .expect("chunk")
        .to_owned();
    assert_refused(
        &call(
            addr,
            "GET",
            &format!("/api/v1/projects/{p2}/snapshots/{snapshot}/chunks/{chunk_id}"),
            Some(token),
            None,
        ),
        404,
        "not_found",
        "chunk via P2",
    );

    // Everything else wants a person's session: full files, drafts,
    // writes, publishing, administration, other projects, pairing.
    let (p1, doc) = (t.p1.as_str(), t.doc1.as_str());
    let source_url = found.json()["hits"][0]["source_url"]
        .as_str()
        .expect("source")
        .to_owned();
    let source_path = &source_url[source_url.find("/api/").expect("api path")..];
    let empty = json!({});
    let refused: Vec<(&str, String, Option<&Value>)> = vec![
        ("GET", "/api/v1/me".into(), None),
        ("GET", "/api/v1/projects".into(), None),
        ("POST", "/api/v1/projects".into(), Some(&empty)),
        ("GET", format!("/api/v1/projects/{p1}"), None),
        ("PATCH", format!("/api/v1/projects/{p1}"), Some(&empty)),
        ("GET", format!("/api/v1/projects/{p1}/members"), None),
        (
            "POST",
            format!("/api/v1/projects/{p1}/members"),
            Some(&empty),
        ),
        ("GET", "/api/v1/users".into(), None),
        ("POST", "/api/v1/users".into(), Some(&empty)),
        ("GET", format!("/api/v1/projects/{p1}/documents"), None),
        (
            "POST",
            format!("/api/v1/projects/{p1}/documents"),
            Some(&empty),
        ),
        (
            "GET",
            format!("/api/v1/projects/{p1}/documents/{doc}"),
            None,
        ),
        (
            "GET",
            format!("/api/v1/projects/{p1}/documents/{doc}/source"),
            None,
        ),
        ("GET", source_path.to_owned(), None),
        (
            "POST",
            format!("/api/v1/projects/{p1}/documents/{doc}/drafts"),
            Some(&empty),
        ),
        (
            "POST",
            format!("/api/v1/projects/{p1}/documents/{doc}/publish"),
            Some(&empty),
        ),
        (
            "POST",
            format!("/api/v1/projects/{p1}/documents/{doc}/withdraw"),
            Some(&empty),
        ),
        (
            "PUT",
            format!("/api/v1/projects/{p1}/documents/{doc}/channels"),
            Some(&empty),
        ),
        ("GET", format!("/api/v1/projects/{p1}/channels"), None),
        (
            "PUT",
            format!("/api/v1/projects/{p1}/channels"),
            Some(&empty),
        ),
        ("POST", "/api/v1/pairings".into(), Some(&empty)),
        ("GET", "/api/v1/bindings".into(), None),
        (
            "POST",
            format!("/api/v1/bindings/{}/revoke", device.binding),
            None,
        ),
        ("POST", "/api/v1/auth/logout".into(), None),
        ("POST", "/api/v1/me/password".into(), Some(&empty)),
    ];
    for (method, path, body) in &refused {
        let reply = call(addr, method, path, Some(token), *body);
        assert_refused(&reply, 401, "session_required", &format!("{method} {path}"));
        assert!(!reply.body.contains("ALPHA731"), "{method} {path}");
    }
    let audited = t.lab.count(
        "SELECT COUNT(*) FROM audit WHERE actor_kind = 'device' AND result = 'denied'
         AND reason = 'session_required'",
    );
    assert_eq!(audited, i64::try_from(refused.len()).expect("count"));
    // The device did not change anything.
    assert_eq!(t.lab.count("SELECT COUNT(*) FROM documents"), 2);

    // The same person on the Web may write (the device may not).
    let created = t.editor_a.request(
        "POST",
        &format!("/api/v1/projects/{p1}/documents"),
        Some(&json!({ "path": "business/new.md", "content": "# Mới\n" }).to_string()),
    );
    assert_eq!(created.status, 201, "{}", created.body);

    // A cookie and a device credential together are refused, on reads and
    // on writes: an agent cannot ride a person's session.
    let auth = format!("Bearer {token}");
    let both = t.editor_a.request_with(
        "GET",
        &status_path(p1),
        &[("Authorization", auth.as_str())],
        None,
    );
    assert_refused(&both, 400, "ambiguous_credentials", "both on status");
    let both = t.editor_a.request_with(
        "POST",
        &format!("/api/v1/projects/{p1}/documents"),
        &[("Authorization", auth.as_str())],
        Some(&json!({ "path": "business/x.md", "content": "x\n" }).to_string()),
    );
    assert_refused(&both, 400, "ambiguous_credentials", "both on create");

    // Unknown and malformed credentials.
    for value in ["rgd_a_0000", "anything", &device.refresh] {
        let reply = device_search(addr, p1, value, "ALPHA731");
        assert_refused(&reply, 401, "invalid_credential", value);
        assert_eq!(
            reply.header("www-authenticate"),
            Some("Bearer realm=\"rag-hub\"")
        );
    }

    // Reads are limited per binding; another device keeps its own budget.
    let other = pair(addr, &t.editor_a, &t.p1, "internal", "Desktop B");
    let mut limited = None;
    for _ in 0..130 {
        let reply = device_status(addr, p1, &device);
        if reply.status != 200 {
            limited = Some(reply);
            break;
        }
    }
    let limited = limited.expect("reads are limited");
    assert_refused(&limited, 429, "rate_limited", "121st read");
    assert!(limited.header("retry-after").is_some());
    assert_eq!(device_status(addr, p1, &other).status, 200);
}

#[test]
fn revoking_one_device_leaves_the_others_working() {
    let t = team();
    let addr = t.lab.addr;
    let first = pair(addr, &t.editor_a, &t.p1, "internal", "Laptop B");
    let second = pair(addr, &t.editor_a, &t.p1, "internal", "Desktop B");
    let elsewhere = pair(addr, &t.editor_a, &t.p2, "internal", "Laptop B P2");
    for device in [&first, &second] {
        assert_eq!(device_status(addr, &t.p1, device).status, 200);
    }

    // Someone else cannot revoke it (nor learn that it exists).
    let revoke = |who: &Browser<'_>, binding: &str| {
        who.request("POST", &format!("/api/v1/bindings/{binding}/revoke"), None)
    };
    assert_refused(
        &revoke(&t.reader_b, &first.binding),
        404,
        "not_found",
        "reader revokes",
    );
    // The owner revokes the first device; the next request is refused.
    let revoked = revoke(&t.editor_a, &first.binding);
    assert_eq!(revoked.status, 200, "{}", revoked.body);
    assert_eq!(revoked.json()["binding"]["status"], "revoked");
    assert_refused(
        &device_status(addr, &t.p1, &first),
        401,
        "credential_revoked",
        "revoked access",
    );
    assert_refused(
        &refresh(addr, &first.refresh),
        401,
        "credential_revoked",
        "revoked refresh",
    );
    // The other devices are untouched.
    assert_eq!(device_status(addr, &t.p1, &second).status, 200);
    assert_eq!(device_status(addr, &t.p2, &elsewhere).status, 200);
    assert_eq!(refresh(addr, &second.refresh).status, 200);

    // The project's admin may cut off a member's device in that project,
    // not in another one.
    assert_refused(
        &revoke(&t.admin1, &elsewhere.binding),
        404,
        "not_found",
        "admin of another project",
    );
    assert_eq!(revoke(&t.admin1, &second.binding).status, 200);
    assert_eq!(device_status(addr, &t.p2, &elsewhere).status, 200);

    let listed = t.editor_a.request("GET", "/api/v1/bindings", None).json();
    let statuses: Vec<&str> = listed["bindings"]
        .as_array()
        .expect("bindings")
        .iter()
        .map(|b| b["status"].as_str().expect("status"))
        .collect();
    assert_eq!(statuses.iter().filter(|s| **s == "revoked").count(), 2);
    assert_eq!(statuses.iter().filter(|s| **s == "active").count(), 1);
    assert_eq!(
        t.lab
            .count("SELECT COUNT(*) FROM audit WHERE action = 'binding.revoke' AND result = 'ok'"),
        2
    );
}

#[test]
fn a_device_revokes_its_own_binding_and_nothing_else() {
    let t = team();
    let addr = t.lab.addr;
    let first = pair(addr, &t.editor_a, &t.p1, "internal", "Laptop B");
    let second = pair(addr, &t.editor_a, &t.p1, "internal", "Desktop B");
    let other = pair(addr, &t.reader_b, &t.p1, "internal", "Laptop C");
    let revoke_self =
        |token: Option<&str>| call(addr, "POST", "/api/v1/device/revoke", token, None);

    // Only a device's own access token: not nothing, not a person's
    // session, not both, not a refresh token or garbage.
    assert_refused(
        &revoke_self(None),
        401,
        "device_credential_required",
        "no token",
    );
    let by_session = t.editor_a.request("POST", "/api/v1/device/revoke", None);
    assert_refused(&by_session, 401, "device_credential_required", "session");
    let both = t.editor_a.request_with(
        "POST",
        "/api/v1/device/revoke",
        &[("Authorization", &format!("Bearer {}", first.access))],
        None,
    );
    assert_refused(&both, 400, "ambiguous_credentials", "cookie and token");
    assert_refused(
        &revoke_self(Some(&first.refresh)),
        401,
        "invalid_credential",
        "refresh token",
    );
    assert_refused(
        &revoke_self(Some("rgd_a_nope")),
        401,
        "invalid_credential",
        "garbage",
    );
    assert_eq!(
        device_status(addr, &t.p1, &first).status,
        200,
        "still active"
    );

    // The first device revokes itself: its next request is refused, the
    // person's other device and someone else's keep working.
    let revoked = revoke_self(Some(&first.access));
    assert_eq!(revoked.status, 200, "{}", revoked.body);
    assert_eq!(
        revoked.json()["binding"],
        json!({"id": first.binding, "status": "revoked"})
    );
    assert_refused(
        &device_status(addr, &t.p1, &first),
        401,
        "credential_revoked",
        "after",
    );
    assert_refused(
        &refresh(addr, &first.refresh),
        401,
        "credential_revoked",
        "refresh",
    );
    assert_refused(
        &revoke_self(Some(&first.access)),
        401,
        "credential_revoked",
        "twice",
    );
    assert_eq!(device_status(addr, &t.p1, &second).status, 200);
    assert_eq!(device_status(addr, &t.p1, &other).status, 200);

    let listed = t.editor_a.request("GET", "/api/v1/bindings", None).json();
    let status_of = |id: &str| {
        listed["bindings"]
            .as_array()
            .expect("bindings")
            .iter()
            .find(|b| b["id"] == id)
            .map(|b| b["status"].as_str().expect("status").to_owned())
    };
    assert_eq!(status_of(&first.binding).as_deref(), Some("revoked"));
    assert_eq!(status_of(&second.binding).as_deref(), Some("active"));
    assert_eq!(
        t.lab.count(
            "SELECT COUNT(*) FROM audit WHERE action = 'binding.revoke' AND result = 'ok' \
             AND actor_kind = 'device'"
        ),
        1
    );
    assert_eq!(
        t.lab
            .count("SELECT COUNT(*) FROM bindings WHERE revoke_reason = 'revoked_by_device'"),
        1
    );
}

#[test]
fn refresh_rotates_access_expires_and_a_reused_refresh_token_revokes() {
    let t = team();
    let addr = t.lab.addr;
    t.lab.clock(Some(T0));
    let device = pair(addr, &t.editor_a, &t.p1, "internal", "Laptop B");

    // Refresh: new tokens; the previous access token stops at once.
    let rotated = refresh(addr, &device.refresh);
    assert_eq!(rotated.status, 200, "{}", rotated.body);
    let rotated = rotated.json();
    let access2 = rotated["access_token"].as_str().expect("access").to_owned();
    let refresh2 = rotated["refresh_token"]
        .as_str()
        .expect("refresh")
        .to_owned();
    assert_ne!(access2, device.access);
    assert_ne!(refresh2, device.refresh);
    assert_eq!(rotated["binding_id"], device.binding.as_str());
    assert_refused(
        &device_status(addr, &t.p1, &device),
        401,
        "credential_revoked",
        "replaced access",
    );
    assert_eq!(device_search(addr, &t.p1, &access2, "ALPHA731").status, 200);

    // An hour later the access token has expired: refresh and go on.
    t.lab.clock(Some("2026-06-01T01:00:01Z"));
    let expired = device_search(addr, &t.p1, &access2, "ALPHA731");
    assert_refused(&expired, 401, "token_expired", "after an hour");
    assert!(expired.header("www-authenticate").is_some());
    let rotated = refresh(addr, &refresh2);
    assert_eq!(rotated.status, 200, "{}", rotated.body);
    let access3 = rotated.json()["access_token"]
        .as_str()
        .expect("access")
        .to_owned();
    let refresh3 = rotated.json()["refresh_token"]
        .as_str()
        .expect("refresh")
        .to_owned();
    assert_eq!(device_search(addr, &t.p1, &access3, "ALPHA731").status, 200);

    // A refresh token that was already used comes back: someone holds a
    // copy. The whole binding is revoked, the newest tokens included.
    assert_refused(
        &refresh(addr, &refresh2),
        401,
        "credential_revoked",
        "reused refresh",
    );
    assert_refused(
        &device_search(addr, &t.p1, &access3, "ALPHA731"),
        401,
        "credential_revoked",
        "after reuse",
    );
    assert_refused(
        &refresh(addr, &refresh3),
        401,
        "credential_revoked",
        "newest refresh after reuse",
    );
    let listed = t.editor_a.request("GET", "/api/v1/bindings", None).json();
    assert_eq!(listed["bindings"][0]["status"], "revoked");
    assert_eq!(
        t.lab
            .count("SELECT COUNT(*) FROM bindings WHERE revoke_reason = 'refresh_reused'"),
        1
    );

    // A binding ends after 30 days: refresh no longer helps, pair again.
    let device = pair(addr, &t.editor_a, &t.p1, "internal", "Laptop B");
    t.lab.clock(Some("2026-07-02T00:00:00Z"));
    assert_refused(
        &device_status(addr, &t.p1, &device),
        401,
        "credential_expired",
        "binding over",
    );
    assert_refused(
        &refresh(addr, &device.refresh),
        401,
        "credential_expired",
        "refresh after the binding",
    );
    let listed = t.editor_a.request("GET", "/api/v1/bindings", None).json();
    assert_eq!(listed["bindings"][0]["status"], "expired");
}

#[test]
fn two_people_two_devices_two_projects_stay_apart_across_a_restart() {
    let mut t = team();
    let addr = t.lab.addr;
    let device_b = pair(addr, &t.reader_b, &t.p1, "internal", "B laptop");
    let device_c = pair(addr, &t.reader_c, &t.p2, "internal", "C laptop");

    let check = |addr: SocketAddr, t: &Team| {
        assert_eq!(
            hit_paths(&device_search(addr, &t.p1, &device_b.access, "ALPHA731")),
            ["business/payment.md"]
        );
        assert_eq!(
            hit_paths(&device_search(addr, &t.p1, &device_b.access, "BRAVO942")),
            Vec::<String>::new()
        );
        assert_eq!(
            hit_paths(&device_search(addr, &t.p2, &device_c.access, "BRAVO942")),
            ["business/payment.md"]
        );
        assert_eq!(
            hit_paths(&device_search(addr, &t.p2, &device_c.access, "ALPHA731")),
            Vec::<String>::new()
        );
        assert_refused(
            &device_status(addr, &t.p2, &device_b),
            404,
            "not_found",
            "B on P2",
        );
        assert_refused(
            &device_status(addr, &t.p1, &device_c),
            404,
            "not_found",
            "C on P1",
        );
    };
    check(addr, &t);

    // The Hub restarts: credentials live in the store, not in memory.
    t.lab.restart();
    let addr = t.lab.addr;
    check(addr, &t);

    // Losing the membership closes the project to the device at once;
    // the other person's device is not affected.
    let admin1 = t.lab.signed_in("admin1");
    let user_b = t.lab.user_id("readerb");
    let removed = admin1.request(
        "DELETE",
        &format!("/api/v1/projects/{}/members/{user_b}", t.p1),
        None,
    );
    assert_eq!(removed.status, 204, "{}", removed.body);
    assert_refused(
        &device_status(addr, &t.p1, &device_b),
        404,
        "not_found",
        "B removed",
    );
    assert_eq!(device_status(addr, &t.p2, &device_c).status, 200);

    // A disabled account's devices stop too.
    let op = t.lab.signed_in("operator");
    let user_c = t.lab.user_id("readerc");
    let disabled = op.request(
        "PATCH",
        &format!("/api/v1/users/{user_c}"),
        Some(&json!({ "status": "disabled" }).to_string()),
    );
    assert_eq!(disabled.status, 200, "{}", disabled.body);
    assert_refused(
        &device_status(addr, &t.p2, &device_c),
        401,
        "credential_revoked",
        "C disabled",
    );
    assert_refused(
        &refresh(addr, &device_c.refresh),
        401,
        "credential_revoked",
        "C refresh",
    );
}

#[test]
fn cloud_channels_need_the_project_and_the_document_to_share() {
    let t = team();
    let addr = t.lab.addr;
    let (p1, doc1) = (t.p1.as_str(), t.doc1.as_str());
    let channels = format!("/api/v1/projects/{p1}/channels");
    let doc_channels = format!("/api/v1/projects/{p1}/documents/{doc1}/channels");
    let put = |who: &Browser<'_>, path: &str, list: &[&str]| {
        who.request("PUT", path, Some(&json!({ "channels": list }).to_string()))
    };

    // Closed by default (internal_only): no cloud pairing.
    assert_refused(
        &issue(&t.editor_a, p1, "claude_cloud", "Cloud B"),
        403,
        "channel_not_enabled",
        "closed channel",
    );
    // ChatGPT never pairs a device (OAuth from L09).
    assert_refused(
        &issue(&t.editor_a, p1, "chatgpt", "GPT"),
        400,
        "invalid_channel",
        "chatgpt pairing",
    );
    let shown = t.editor_a.request("GET", &channels, None).json();
    assert_eq!(shown["channels"], json!([]));
    // Only the project's admin opens a channel.
    assert_refused(
        &put(&t.editor_a, &channels, &["claude_cloud"]),
        403,
        "role_required",
        "editor opens",
    );
    assert_refused(
        &put(&t.admin1, &channels, &["bogus"]),
        400,
        "invalid_channel",
        "unknown channel",
    );
    let opened = put(&t.admin1, &channels, &["claude_cloud"]);
    assert_eq!(opened.status, 200, "{}", opened.body);
    assert_eq!(opened.json()["channels"], json!(["claude_cloud"]));

    // A cloud device sees nothing until a document is shared with it.
    let cloud = pair(addr, &t.editor_a, p1, "claude_cloud", "Cloud B");
    let internal = pair(addr, &t.editor_a, p1, "internal", "Laptop B");
    let empty = device_search(addr, p1, &cloud.access, "ALPHA731");
    assert_eq!(hit_paths(&empty), Vec::<String>::new());
    assert_eq!(empty.json()["status"], "no_match");
    for leak in ["ALPHA731", "business/payment.md", doc1] {
        assert!(!empty.body.contains(leak), "{leak} leaked: {}", empty.body);
    }
    let status = device_status(addr, p1, &cloud).json();
    assert_eq!(
        (status["documents"].clone(), status["chunks"].clone()),
        (json!(0), json!(0))
    );

    // Only channels the project opened, only by its admin.
    assert_refused(
        &put(&t.admin1, &doc_channels, &["chatgpt"]),
        403,
        "channel_not_enabled",
        "share with a closed channel",
    );
    assert_refused(
        &put(&t.editor_a, &doc_channels, &["claude_cloud"]),
        403,
        "role_required",
        "editor shares",
    );
    let shared = put(&t.admin1, &doc_channels, &["claude_cloud"]);
    assert_eq!(shared.status, 200, "{}", shared.body);
    assert_eq!(shared.json()["document"]["classification"], "cloud_allowed");
    assert_eq!(
        hit_paths(&device_search(addr, p1, &cloud.access, "ALPHA731")),
        ["business/payment.md"]
    );

    // Closing the project's channel hides it again, in the same shape as
    // an empty store; the internal device keeps reading.
    assert_eq!(put(&t.admin1, &channels, &[]).status, 200);
    let closed = device_search(addr, p1, &cloud.access, "ALPHA731");
    assert_eq!(hit_paths(&closed), Vec::<String>::new());
    let (a, b) = (empty.json(), closed.json());
    let keys = |v: &Value| {
        v.as_object()
            .expect("object")
            .keys()
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(&a), keys(&b));
    assert_eq!(
        (a["status"].clone(), a["warnings"].clone()),
        (b["status"].clone(), b["warnings"].clone())
    );
    assert_eq!(
        hit_paths(&device_search(addr, p1, &internal.access, "ALPHA731")),
        ["business/payment.md"]
    );

    // Reopened, but the document is back to internal_only: still nothing.
    assert_eq!(put(&t.admin1, &channels, &["claude_cloud"]).status, 200);
    let unshared = put(&t.admin1, &doc_channels, &[]);
    assert_eq!(
        unshared.json()["document"]["classification"],
        "internal_only"
    );
    assert_eq!(
        hit_paths(&device_search(addr, p1, &cloud.access, "ALPHA731")),
        Vec::<String>::new()
    );

    // Closing a channel between claim and confirmation cancels the pairing.
    let (id, code) = issued_code(&issue(&t.editor_a, p1, "claude_cloud", "Late cloud"));
    let secret = new_secret();
    assert_eq!(claim(addr, &code, p1, "B-PC", &secret).status, 200);
    assert_eq!(put(&t.admin1, &channels, &[]).status, 200);
    assert_refused(
        &confirm(&t.editor_a, &id, p1),
        403,
        "channel_not_enabled",
        "confirm on a closed channel",
    );
    assert_refused(&redeem(addr, &id, &secret), 409, "pairing_closed", "redeem");

    // P2's document never reaches P1's devices, whatever the channels.
    let _ = (&t.op, &t.admin2, &t.reader_c, &t.doc2);
    assert_refused(
        &device_search(addr, &t.p2, &internal.access, "BRAVO942"),
        404,
        "not_found",
        "P2 from P1's device",
    );
}

fn device_chunk(
    addr: SocketAddr,
    project: &str,
    snapshot: &str,
    chunk: &str,
    token: &str,
) -> Reply {
    call(
        addr,
        "GET",
        &format!("/api/v1/projects/{project}/snapshots/{snapshot}/chunks/{chunk}"),
        Some(token),
        None,
    )
}

fn text_of(reply: &Reply, key: &str) -> String {
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply.json()[key].as_str().expect(key).to_owned()
}

#[test]
fn a_device_reads_the_current_revision_and_nothing_else_of_the_hub() {
    let t = team();
    let addr = t.lab.addr;
    t.lab.clock(Some(T0));
    let (p1, doc1) = (t.p1.as_str(), t.doc1.as_str());
    let device = pair(addr, &t.reader_b, p1, "internal", "Laptop B");

    let first = device_search(addr, p1, &device.access, "ALPHA731");
    let s1 = text_of(&first, "snapshot");
    let c1 = first.json()["hits"][0]["chunk_id"]
        .as_str()
        .expect("chunk")
        .to_owned();
    let old = device_chunk(addr, p1, &s1, &c1, &device.access);
    assert!(text_of(&old, "text").contains("24 giờ"), "{}", old.body);
    let r1 = text_of(&old, "revision");

    // The admin publishes a new revision through the Web session.
    let draft = t.admin1.request(
        "POST",
        &format!("/api/v1/projects/{p1}/documents/{doc1}/drafts"),
        Some(&json!({ "content": P1_NEW_TEXT }).to_string()),
    );
    assert_eq!(draft.status, 201, "{}", draft.body);
    let draft_id = draft.json()["draft"]["id"]
        .as_str()
        .expect("draft")
        .to_owned();
    publish(&t.admin1, p1, doc1, &draft_id);

    // The device's next requests read the new revision only.
    let status = device_status(addr, p1, &device);
    let second = device_search(addr, p1, &device.access, "ALPHA731");
    let s2 = text_of(&second, "snapshot");
    assert_ne!(s1, s2);
    assert_eq!(text_of(&status, "snapshot"), s2);
    assert!(second.body.contains("48 giờ") && !second.body.contains("24 giờ"));
    let c2 = second.json()["hits"][0]["chunk_id"]
        .as_str()
        .expect("chunk")
        .to_owned();
    let new = device_chunk(addr, p1, &s2, &c2, &device.access);
    assert!(text_of(&new, "text").contains("48 giờ"), "{}", new.body);
    assert_ne!(text_of(&new, "revision"), r1);
    let stale = device_chunk(addr, p1, &s1, &c1, &device.access);
    assert_refused(&stale, 409, "stale_snapshot", "old snapshot");
    assert!(!stale.body.contains("24 giờ"));

    // No Hub path, no credential, nothing of the other project.
    let root = t.lab.dir.path().to_string_lossy().into_owned();
    let leaks = [
        root.clone(),
        root.replace('\\', "/"),
        root.replace('\\', "\\\\"),
        "rgd_".to_owned(),
        t.p2.clone(),
        t.doc2.clone(),
        "BRAVO942".to_owned(),
    ];
    for reply in [&status, &second, &new, &stale] {
        for leak in &leaks {
            assert!(
                !reply.body.contains(leak.as_str()),
                "{leak}: {}",
                reply.body
            );
        }
    }
}

#[test]
fn a_cloud_device_gets_no_replaced_rule_and_no_rule_without_its_exception() {
    let t = team();
    let addr = t.lab.addr;
    t.lab.clock(Some(T0));
    let p1 = t.p1.as_str();
    let put = |path: &str, list: &[&str]| {
        t.admin1
            .request("PUT", path, Some(&json!({ "channels": list }).to_string()))
    };
    let share = |doc: &str, list: &[&str]| {
        let reply = put(
            &format!("/api/v1/projects/{p1}/documents/{doc}/channels"),
            list,
        );
        assert_eq!(reply.status, 200, "{}", reply.body);
    };
    let opened = put(
        &format!("/api/v1/projects/{p1}/channels"),
        &["claude_cloud"],
    );
    assert_eq!(opened.status, 200, "{}", opened.body);
    let cloud = pair(addr, &t.reader_b, p1, "claude_cloud", "Cloud B");
    let internal = pair(addr, &t.reader_b, p1, "internal", "Laptop B");

    // B replaces A, but only the internal channel may read B: the cloud
    // device gets neither (no fallback to A) and learns nothing of B.
    let a = create_and_publish(
        &t.admin1,
        p1,
        "policy/retention-a.md",
        "# Lưu trữ\n\n## Kết quả\nRETAIN913 giữ kết quả trong 24 giờ.\n",
    );
    let b = create_and_publish(
        &t.admin1,
        p1,
        "policy/retention-b.md",
        "# Lưu trữ\n\n## Kết quả\nRETAIN913 giữ kết quả trong 48 giờ.\n",
    );
    let va = t.lab.approve(p1, "retention", &a, PAST, None, &[]);
    t.lab
        .approve(p1, "retention", &b, LATER_PAST, Some(&va), &[]);
    share(&a, &["claude_cloud"]);
    // What a search that matches nothing looks like to this device: hidden
    // rules must look exactly the same (no count, no reason, no hint).
    let shape = |reply: &Reply| {
        let body = reply.json();
        (
            body["status"].clone(),
            body["truncated"].clone(),
            body["warnings"].clone(),
            body["hits"].clone(),
        )
    };
    let nothing = shape(&device_search(addr, p1, &cloud.access, "NOSUCH000"));
    assert_eq!(nothing.0, "no_match");
    let hidden = device_search(addr, p1, &cloud.access, "RETAIN913");
    assert_eq!(hit_paths(&hidden), Vec::<String>::new());
    assert_eq!(shape(&hidden), nothing, "replaced rule shows a trace");
    for leak in [a.as_str(), b.as_str(), "retention-", "24 giờ", "48 giờ"] {
        assert!(!hidden.body.contains(leak), "{leak}: {}", hidden.body);
    }
    assert_eq!(
        hit_paths(&device_search(addr, p1, &internal.access, "RETAIN913")),
        ["policy/retention-b.md"]
    );

    // C needs exception D, and D is internal only: no C for the cloud.
    let d = create_and_publish(
        &t.admin1,
        p1,
        "policy/refund-exception.md",
        "# Ngoại lệ\n\n## Hoàn tiền\nREFUND557 với thẻ quốc tế hoàn trong 14 ngày.\n",
    );
    let c = create_and_publish(
        &t.admin1,
        p1,
        "policy/refund.md",
        "# Hoàn tiền\n\n## Thời hạn\nREFUND557 hoàn tiền trong 7 ngày.\n",
    );
    t.lab.approve(p1, "refund", &c, PAST, None, &[&d]);
    share(&c, &["claude_cloud"]);
    let partial = device_search(addr, p1, &cloud.access, "REFUND557");
    assert_eq!(hit_paths(&partial), Vec::<String>::new());
    assert_eq!(shape(&partial), nothing, "hidden group shows a trace");
    for leak in [c.as_str(), d.as_str(), "policy/refund", "14 ngày", "7 ngày"] {
        assert!(!partial.body.contains(leak), "{leak}: {}", partial.body);
    }
    let both = ["policy/refund.md", "policy/refund-exception.md"];
    assert_eq!(
        hit_paths(&device_search(addr, p1, &internal.access, "REFUND557")),
        both
    );

    // D shared too: the cloud device gets the rule with its exception.
    share(&d, &["claude_cloud"]);
    let whole = device_search(addr, p1, &cloud.access, "REFUND557");
    assert_eq!(hit_paths(&whole), both);
    let snapshot = text_of(&whole, "snapshot");
    let d_chunk = whole.json()["hits"][1]["chunk_id"]
        .as_str()
        .expect("chunk")
        .to_owned();

    // D is unshared between search and get: its chunk is gone for the
    // cloud device, and C goes with it; the internal device keeps both.
    share(&d, &[]);
    assert_refused(
        &device_chunk(addr, p1, &snapshot, &d_chunk, &cloud.access),
        404,
        "not_found",
        "exception unshared after search",
    );
    let after = device_search(addr, p1, &cloud.access, "REFUND557");
    assert_eq!(hit_paths(&after), Vec::<String>::new());
    assert_eq!(shape(&after), nothing, "unshared exception shows a trace");
    assert_eq!(
        hit_paths(&device_search(addr, p1, &internal.access, "REFUND557")),
        both
    );
    assert_eq!(
        device_chunk(addr, p1, &snapshot, &d_chunk, &internal.access).status,
        200
    );
}

const P1_NEW_TEXT: &str = "# Đối soát\n\n## Nội bộ\nALPHA731 được xử lý sau 48 giờ.\n";
/// Rules in effect well before `T0`.
const PAST: &str = "2026-01-01T00:00:00Z";
const LATER_PAST: &str = "2026-03-01T00:00:00Z";

impl Lab {
    /// Approves a rule version as admin1 (rule relations have no REST
    /// route before L12).
    fn approve(
        &self,
        project: &str,
        rule: &str,
        doc: &str,
        from: &str,
        supersedes: Option<&str>,
        requires: &[&str],
    ) -> String {
        let (project, rule, doc, from) = (
            project.to_owned(),
            rule.to_owned(),
            doc.to_owned(),
            from.to_owned(),
        );
        let supersedes = supersedes.map(str::to_owned);
        let requires: Vec<String> = requires.iter().map(|d| (*d).to_owned()).collect();
        self.hub
            .as_ref()
            .expect("hub")
            .state()
            .store()
            .expect("store ready")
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
                        origin: rules::Origin::Approved,
                    },
                    None,
                )?)
            })
            .expect("store")
            .expect("approve")
            .id
    }

    /// The id of a lab account, read from the store.
    fn user_id(&self, login: &str) -> String {
        let login = login.to_owned();
        self.hub
            .as_ref()
            .expect("hub")
            .state()
            .store()
            .expect("store ready")
            .read(move |conn| {
                conn.query_row("SELECT id FROM users WHERE login = ?1", [&login], |row| {
                    row.get(0)
                })
                .map_err(StoreError::from)
            })
            .expect("user id")
    }
}
