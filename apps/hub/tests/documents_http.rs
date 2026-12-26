//! L03-T01 over real HTTP on loopback: documents and drafts in two projects
//! with the same name, ETag preconditions, content checks before anything is
//! stored, access decided again on every open and the exact published bytes
//! as a download. Lab accounts and fixture text only.

mod common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Browser, Reply};
use rag_documents::{rules, sha256_hex};
use rag_hub::runtime::NetProfile;
use rag_hub::{Hub, HubConfig, RunningHub};
use rag_store::{Store, StoreError};
use serde_json::{Value, json};

const PASSWORD: &str = "lab only passphrase 0001";
const PATH: &str = "business/payment.md";
/// CRLF on purpose: line 4 holds the code, and the bytes must come back as is.
const P1_TEXT: &str = "# Đối soát\r\n\r\n## Nội bộ\r\nALPHA731 được xử lý sau 24 giờ.\r\n";
const P2_TEXT: &str = "# Đối soát\n\n## Liên ngân hàng\nBRAVO942 được xử lý sau 10 phút.\n";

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
            _dir: dir,
            root,
            rt,
            hub: Some(hub),
            addr,
        }
    }

    /// Stops the Hub and starts it again on the same data root (a new
    /// port: sign in again).
    fn restart(&mut self) {
        if let Some(hub) = self.hub.take() {
            self.rt.block_on(hub.shutdown()).expect("shutdown");
        }
        let hub = start(&self.rt, &self.root);
        self.addr = hub.local_addr();
        self.hub = Some(hub);
    }

    /// Fixes the Hub clock used for rule effective dates (debug builds).
    fn clock(&self, utc: Option<&str>) {
        self.hub.as_ref().expect("hub").state().set_test_clock(utc);
    }

    fn signed_in(&self, login: &str) -> Browser<'static> {
        let mut browser = Browser::dev(self.addr);
        let reply = browser.login(login, PASSWORD);
        assert_eq!(reply.status, 200, "login {login}: {}", reply.body);
        browser
    }

    fn store(&self) -> Arc<Store> {
        self.hub
            .as_ref()
            .expect("hub")
            .state()
            .store()
            .expect("store ready")
    }

    fn count(&self, sql: &'static str) -> i64 {
        self.store()
            .read(|conn| {
                conn.query_row(sql, [], |row| row.get(0))
                    .map_err(StoreError::from)
            })
            .expect("count")
    }
}

/// Publishes through REST: reads the document's ETag and head, posts the
/// draft with a fresh `Idempotency-Key`, waits for the job. Returns the
/// new revision.
fn publish(who: &Browser<'_>, project: &str, doc: &str, draft: &str) -> String {
    let meta = who.request("GET", &document(project, doc), None);
    assert_eq!(meta.status, 200, "{}", meta.body);
    let etag = meta.header("etag").expect("etag").to_owned();
    let base = meta.json()["document"]["head"]["revision_id"].clone();
    let key = format!("test-{}", uuid::Uuid::new_v4());
    let body = json!({ "draft_id": draft, "base_revision_id": base }).to_string();
    let reply = who.request_with(
        "POST",
        &publish_path(project, doc),
        &[("If-Match", &etag), ("Idempotency-Key", &key)],
        Some(&body),
    );
    assert_eq!(reply.status, 202, "{}", reply.body);
    let job = wait_job(who, reply.header("location").expect("location"));
    assert_eq!(job["state"], "published", "{job}");
    job["revision_id"].as_str().expect("revision").to_owned()
}

/// Polls a job until it leaves the pending states.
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

fn publish_path(project: &str, id: &str) -> String {
    format!("/api/v1/projects/{project}/documents/{id}/publish")
}

/// Operator, two admins, two editors and two readers; P1 and P2 are both
/// called "Payments".
struct Team {
    lab: Lab,
    op: Browser<'static>,
    admin1: Browser<'static>,
    admin2: Browser<'static>,
    editor_a: Browser<'static>,
    editor_e: Browser<'static>,
    reader_b: Browser<'static>,
    reader_c: Browser<'static>,
    p1: String,
    p2: String,
}

fn team() -> Team {
    let lab = Lab::new();
    let op = lab.signed_in("operator");
    let mut ids = std::collections::HashMap::new();
    for login in [
        "admin1", "admin2", "editora", "editore", "readerb", "readerc",
    ] {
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
        (&admin1, &p1, "editore", "editor"),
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
    Team {
        editor_a: lab.signed_in("editora"),
        editor_e: lab.signed_in("editore"),
        reader_b: lab.signed_in("readerb"),
        reader_c: lab.signed_in("readerc"),
        lab,
        op,
        admin1,
        admin2,
        p1,
        p2,
    }
}

fn documents(project: &str) -> String {
    format!("/api/v1/projects/{project}/documents")
}

fn document(project: &str, id: &str) -> String {
    format!("/api/v1/projects/{project}/documents/{id}")
}

fn source(project: &str, id: &str) -> String {
    format!("/api/v1/projects/{project}/documents/{id}/source")
}

fn new_draft(project: &str, id: &str) -> String {
    format!("/api/v1/projects/{project}/documents/{id}/drafts")
}

fn draft(project: &str, id: &str) -> String {
    format!("/api/v1/projects/{project}/drafts/{id}")
}

fn search(who: &Browser<'_>, project: &str, body: Value) -> Reply {
    who.request(
        "POST",
        &format!("/api/v1/projects/{project}/search"),
        Some(&body.to_string()),
    )
}

fn create(who: &Browser<'_>, project: &str, body: Value) -> Reply {
    who.request("POST", &documents(project), Some(&body.to_string()))
}

/// Creates `PATH` with `text`; returns (document id, draft id, draft ETag).
fn create_ok(who: &Browser<'_>, project: &str, text: &str) -> (String, String, String) {
    let reply = create(who, project, json!({ "path": PATH, "content": text }));
    assert_eq!(reply.status, 201, "{}", reply.body);
    let body = reply.json();
    let etag = body["draft"]["etag"].as_str().expect("etag").to_owned();
    assert_eq!(reply.header("etag"), Some(quoted(&etag).as_str()));
    (
        body["document"]["id"].as_str().expect("id").to_owned(),
        body["draft"]["id"].as_str().expect("id").to_owned(),
        etag,
    )
}

fn quoted(etag: &str) -> String {
    format!("\"{etag}\"")
}

fn save(who: &Browser<'_>, project: &str, id: &str, if_match: Option<&str>, text: &str) -> Reply {
    let headers: Vec<(&str, &str)> = if_match.map(|tag| ("If-Match", tag)).into_iter().collect();
    let body = json!({ "content": text }).to_string();
    who.request_with("PUT", &draft(project, id), &headers, Some(&body))
}

fn assert_not_found(reply: &Reply, what: &str) {
    assert_eq!(reply.status, 404, "{what}: {}", reply.body);
    assert_eq!(reply.code(), "not_found", "{what}");
}

// ----------------------------------------------------------------- tests ----

#[test]
fn two_projects_with_the_same_name_keep_their_documents_apart() {
    let t = team();
    let (d1, draft1, _) = create_ok(&t.editor_a, &t.p1, P1_TEXT);
    let (d2, draft2, _) = create_ok(&t.editor_a, &t.p2, P2_TEXT);
    assert_ne!(d1, d2);

    // Each project resolves only its own ids, even for a member of both.
    assert_not_found(
        &t.editor_a.request("GET", &document(&t.p2, &d1), None),
        "d1 via P2",
    );
    assert_not_found(
        &t.editor_a.request("GET", &draft(&t.p2, &draft1), None),
        "draft1 via P2",
    );
    assert_not_found(
        &t.editor_a.request("GET", &draft(&t.p1, &draft2), None),
        "draft2 via P1",
    );
    let in_p1 = t.editor_a.request("GET", &draft(&t.p1, &draft1), None);
    assert_eq!(in_p1.status, 200, "{}", in_p1.body);
    assert_eq!(in_p1.json()["content"], P1_TEXT);

    // The same logical path cannot be taken twice in one project, in any case.
    for path in [PATH, "Business/Payment.md"] {
        let again = create(&t.editor_a, &t.p1, json!({ "path": path, "content": "x" }));
        assert_eq!(
            (again.status, again.code().as_str()),
            (409, "path_exists"),
            "{path}"
        );
    }

    publish(&t.editor_a, &t.p1, &d1, &draft1);
    publish(&t.editor_a, &t.p2, &d2, &draft2);
    let b = t.reader_b.request("GET", &source(&t.p1, &d1), None);
    let c = t.reader_c.request("GET", &source(&t.p2, &d2), None);
    assert_eq!((b.status, b.body.as_str()), (200, P1_TEXT));
    assert_eq!((c.status, c.body.as_str()), (200, P2_TEXT));
    // A reader of one "Payments" learns nothing about the other.
    assert_not_found(
        &t.reader_b.request("GET", &source(&t.p2, &d2), None),
        "B on P2",
    );
    assert_not_found(
        &t.reader_c.request("GET", &document(&t.p1, &d1), None),
        "C on P1",
    );
    assert_not_found(
        &t.admin2.request("GET", &source(&t.p1, &d1), None),
        "admin2 on P1",
    );
}

#[test]
fn drafts_stay_private_until_published() {
    let t = team();
    let (doc, draft_id, _) = create_ok(&t.editor_a, &t.p1, P1_TEXT);

    for (who, name) in [(&t.editor_a, "author"), (&t.admin1, "admin")] {
        let reply = who.request("GET", &draft(&t.p1, &draft_id), None);
        assert_eq!(reply.status, 200, "{name}: {}", reply.body);
        assert_eq!(reply.json()["content"], P1_TEXT, "{name}");
    }
    for (who, name) in [
        (&t.editor_e, "other editor"),
        (&t.reader_b, "reader"),
        (&t.reader_c, "outsider"),
        (&t.op, "operator"),
    ] {
        assert_not_found(&who.request("GET", &draft(&t.p1, &draft_id), None), name);
    }
    // A never-published document does not exist for readers.
    for (who, name) in [(&t.reader_b, "reader"), (&t.op, "operator")] {
        assert_not_found(&who.request("GET", &document(&t.p1, &doc), None), name);
        assert_not_found(&who.request("GET", &source(&t.p1, &doc), None), name);
    }
    // Its author sees the metadata; there is no published text to download.
    let meta = t.editor_a.request("GET", &document(&t.p1, &doc), None);
    assert_eq!(meta.status, 200, "{}", meta.body);
    assert!(meta.json()["document"]["head"].is_null());
    assert!(meta.json()["content"].is_null());
    assert_not_found(
        &t.editor_a.request("GET", &source(&t.p1, &doc), None),
        "no head",
    );

    // Nothing derived from the draft reaches revisions, the index or search.
    assert_eq!(t.lab.count("SELECT count(*) FROM revisions"), 0);
    assert_eq!(t.lab.count("SELECT count(*) FROM chunks"), 0);
    let nobody_finds = |query: &str| {
        for (who, name) in [
            (&t.editor_a, "author"),
            (&t.admin1, "admin"),
            (&t.editor_e, "other editor"),
            (&t.reader_b, "reader"),
        ] {
            let reply = search(who, &t.p1, json!({ "query": query, "k": 10 }));
            assert_eq!(reply.status, 200, "{name}: {}", reply.body);
            assert_eq!(reply.json()["status"], "no_match", "{name}: {query}");
            assert_eq!(reply.json()["hits"], json!([]), "{name}: {query}");
        }
    };
    nobody_finds("ALPHA731");
    nobody_finds("xu ly sau 24 gio");

    // Once published, a new draft of it stays out of search as well.
    publish(&t.editor_a, &t.p1, &doc, &draft_id);
    let reply = t.editor_a.request(
        "POST",
        &new_draft(&t.p1, &doc),
        Some(&json!({ "content": "# Đối soát\n\nOMEGA555 bản nháp chưa công bố.\n" }).to_string()),
    );
    assert_eq!(reply.status, 201, "{}", reply.body);
    nobody_finds("OMEGA555");
    let found = search(&t.reader_b, &t.p1, json!({ "query": "ALPHA731" }));
    assert_eq!(found.json()["status"], "ok", "{}", found.body);
}

#[test]
fn saving_a_draft_needs_its_current_etag() {
    let t = team();
    let (_, id, e1) = create_ok(&t.editor_a, &t.p1, P1_TEXT);
    let v2 = P1_TEXT.replace("24 giờ", "48 giờ");

    for (if_match, status, code) in [
        (None, 428, "precondition_required"),
        (Some("*"), 428, "precondition_required"),
        (Some("\"not-the-tag\""), 412, "etag_mismatch"),
        // Weak tags never match: drafts compare strongly.
        (Some(&*format!("W/\"{e1}\"")), 412, "etag_mismatch"),
    ] {
        let reply = save(&t.editor_a, &t.p1, &id, if_match, &v2);
        assert_eq!(
            (reply.status, reply.code().as_str()),
            (status, code),
            "{if_match:?}"
        );
        if status == 412 {
            assert_eq!(
                reply.header("etag"),
                Some(quoted(&e1).as_str()),
                "current tag named"
            );
        }
    }

    let saved = save(&t.editor_a, &t.p1, &id, Some(&quoted(&e1)), &v2);
    assert_eq!(saved.status, 200, "{}", saved.body);
    let e2 = saved.json()["draft"]["etag"]
        .as_str()
        .expect("etag")
        .to_owned();
    assert_ne!(e2, e1);
    assert_eq!(saved.header("etag"), Some(quoted(&e2).as_str()));
    assert_eq!(saved.json()["draft"]["sha256"], sha256_hex(v2.as_bytes()));

    // Someone still holding e1 cannot overwrite e2; they are told the new tag.
    let late = save(&t.admin1, &t.p1, &id, Some(&quoted(&e1)), "overwrite");
    assert_eq!((late.status, late.code().as_str()), (412, "etag_mismatch"));
    assert_eq!(late.header("etag"), Some(quoted(&e2).as_str()));
    let now = t.editor_a.request("GET", &draft(&t.p1, &id), None);
    assert_eq!(now.json()["content"], v2.as_str());
    assert_eq!(now.header("etag"), Some(quoted(&e2).as_str()));

    // A list of tags matches when one of them is current.
    let listed = format!("\"stale\", {}", quoted(&e2));
    let ok = save(&t.editor_a, &t.p1, &id, Some(&listed), P1_TEXT);
    assert_eq!(ok.status, 200, "{}", ok.body);
}

#[test]
fn content_is_checked_before_anything_is_stored() {
    let t = team();
    let over_limit = "a".repeat(512 * 1024 + 1);
    let fake_key = "-----BEGIN OPENSSH PRIVATE KEY-----\nlab fixture, not a key\n-----END OPENSSH PRIVATE KEY-----\n";
    let wrong_hash = "0".repeat(64);
    let cases: Vec<(Value, u16, &str)> = vec![
        (
            json!({ "path": "notes/a.pdf", "content": "x" }),
            415,
            "unsupported_file_type",
        ),
        (
            json!({ "path": "notes/a.md", "content": "x", "media_type": "text/html" }),
            415,
            "unsupported_media_type",
        ),
        (
            json!({ "path": "notes/a.md", "content": "x", "media_type": "text/plain" }),
            415,
            "media_type_mismatch",
        ),
        (
            json!({ "path": "../outside.md", "content": "x" }),
            400,
            "path_outside_project",
        ),
        (
            json!({ "path": "notes/../../outside.md", "content": "x" }),
            400,
            "path_outside_project",
        ),
        (
            json!({ "path": "/etc/a.md", "content": "x" }),
            400,
            "path_outside_project",
        ),
        (
            json!({ "path": "C:/Windows/a.md", "content": "x" }),
            400,
            "path_outside_project",
        ),
        (
            json!({ "path": "notes\\a.md", "content": "x" }),
            400,
            "path_outside_project",
        ),
        (
            json!({ "path": "notes/con.md", "content": "x" }),
            400,
            "invalid_path",
        ),
        (
            json!({ "path": "notes/a.md", "content": "<script>alert(1)</script>" }),
            422,
            "executable_html",
        ),
        (
            json!({ "path": "notes/a.md", "content": "[x](javascript:alert(1))" }),
            422,
            "executable_html",
        ),
        (
            json!({ "path": "notes/a.md", "content": "<img src=x onerror=alert(1)>" }),
            422,
            "executable_html",
        ),
        (
            json!({ "path": "notes/a.md", "content": fake_key }),
            422,
            "private_key_detected",
        ),
        (
            json!({ "path": "notes/a.md", "content": "a\u{202E}b" }),
            400,
            "invalid_characters",
        ),
        (
            json!({ "path": "notes/a.md", "content": "ok", "sha256": wrong_hash }),
            400,
            "sha256_mismatch",
        ),
        (
            json!({ "path": "notes/a.md", "content": over_limit }),
            413,
            "document_too_large",
        ),
    ];
    for (body, status, code) in &cases {
        let reply = create(&t.editor_a, &t.p1, body.clone());
        assert_eq!(
            (reply.status, reply.code().as_str()),
            (*status, *code),
            "{}",
            body["path"]
        );
        assert!(!reply.body.contains("alert(1)"), "input is not echoed");
    }
    // The transport limit for document routes: 2 MiB of JSON.
    let huge = json!({ "path": "notes/a.md", "content": "b".repeat(2 * 1024 * 1024) });
    let reply = create(&t.editor_a, &t.p1, huge);
    assert_eq!(
        (reply.status, reply.code().as_str()),
        (413, "payload_too_large")
    );
    for table in ["documents", "drafts", "blobs"] {
        let sql: &'static str = match table {
            "documents" => "SELECT count(*) FROM documents",
            "drafts" => "SELECT count(*) FROM drafts",
            _ => "SELECT count(*) FROM blobs",
        };
        assert_eq!(t.lab.count(sql), 0, "{table} untouched");
    }

    // Documents larger than the 64 KiB default body limit are accepted.
    let large = "đối soát nội bộ\n".repeat(20 * 1024);
    assert!(large.len() > 300 * 1024 && large.len() < 512 * 1024);
    let reply = create(
        &t.editor_a,
        &t.p1,
        json!({ "path": "notes/large.md", "content": large, "sha256": sha256_hex(large.as_bytes()) }),
    );
    assert_eq!(
        reply.status,
        201,
        "{}",
        &reply.body[..reply.body.len().min(200)]
    );

    // Saving a draft runs the same checks and keeps the previous text.
    let draft_id = reply.json()["draft"]["id"].as_str().expect("id").to_owned();
    let etag = reply.header("etag").expect("etag").to_owned();
    let refused = save(
        &t.editor_a,
        &t.p1,
        &draft_id,
        Some(&etag),
        "<iframe src=x></iframe>",
    );
    assert_eq!(
        (refused.status, refused.code().as_str()),
        (422, "executable_html")
    );
    let kept = t.editor_a.request("GET", &draft(&t.p1, &draft_id), None);
    assert_eq!(kept.json()["content"], large.as_str());
}

#[test]
fn every_open_decides_access_again() {
    let t = team();
    let (doc, draft_id, _) = create_ok(&t.editor_a, &t.p1, P1_TEXT);
    publish(&t.editor_a, &t.p1, &doc, &draft_id);
    assert_eq!(
        t.reader_b.request("GET", &source(&t.p1, &doc), None).status,
        200
    );

    // Removing B takes effect on B's next open, with the same session.
    let reader_b_id = {
        let me = t.reader_b.request("GET", "/api/v1/me", None);
        me.json()["user"]["id"].as_str().expect("id").to_owned()
    };
    let removed = t.admin1.request(
        "DELETE",
        &format!("/api/v1/projects/{}/members/{reader_b_id}", t.p1),
        None,
    );
    assert_eq!(removed.status, 204, "{}", removed.body);
    assert_not_found(
        &t.reader_b.request("GET", &source(&t.p1, &doc), None),
        "source",
    );
    assert_not_found(
        &t.reader_b.request("GET", &document(&t.p1, &doc), None),
        "document",
    );
    let audited = t.lab.count(
        "SELECT count(*) FROM audit WHERE action IN ('document.source', 'document.view')
            AND result = 'denied'",
    );
    assert_eq!(audited, 2, "both refusals are audited");

    // A restricted document needs a grant on top of membership.
    let restricted = create(
        &t.editor_a,
        &t.p1,
        json!({ "path": "secret/plan.md", "content": "x", "restricted": true }),
    );
    assert_eq!(
        (restricted.status, restricted.code().as_str()),
        (403, "restricted_needs_admin")
    );
    let by_admin = create(
        &t.admin1,
        &t.p1,
        json!({ "path": "secret/plan.md", "content": "GAMMA555", "restricted": true }),
    );
    assert_eq!(by_admin.status, 201, "{}", by_admin.body);
    let secret = by_admin.json()["document"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let secret_draft = by_admin.json()["draft"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    publish(&t.admin1, &t.p1, &secret, &secret_draft);
    assert_eq!(
        t.admin1
            .request("GET", &source(&t.p1, &secret), None)
            .status,
        200
    );
    for (who, name) in [
        (&t.editor_e, "editor without grant"),
        (&t.editor_a, "author without grant"),
    ] {
        let reply = who.request("GET", &source(&t.p1, &secret), None);
        assert_not_found(&reply, name);
        assert!(!reply.body.contains("GAMMA555"));
    }

    // Disabling an account ends its session on the next request.
    let editor_a_id = {
        let me = t.editor_a.request("GET", "/api/v1/me", None);
        me.json()["user"]["id"].as_str().expect("id").to_owned()
    };
    let disabled = t.op.request(
        "PATCH",
        &format!("/api/v1/users/{editor_a_id}"),
        Some(&json!({ "status": "disabled" }).to_string()),
    );
    assert_eq!(disabled.status, 200, "{}", disabled.body);
    let reply = t.editor_a.request("GET", &source(&t.p1, &doc), None);
    assert_eq!(reply.status, 401, "{}", reply.body);
}

#[test]
fn the_source_is_the_exact_published_bytes_as_a_download() {
    let t = team();
    let (doc, draft_id, _) = create_ok(&t.editor_a, &t.p1, P1_TEXT);
    let revision = publish(&t.editor_a, &t.p1, &doc, &draft_id);

    let meta = t.reader_b.request("GET", &document(&t.p1, &doc), None);
    assert_eq!(meta.status, 200, "{}", meta.body);
    let view = meta.json();
    assert_eq!(view["content"], P1_TEXT, "CRLF kept in the JSON text too");
    assert_eq!(view["document"]["head"]["revision_id"], revision.as_str());
    assert_eq!(
        view["document"]["head"]["sha256"],
        sha256_hex(P1_TEXT.as_bytes())
    );
    let etag = view["document"]["etag"].as_str().expect("etag").to_owned();

    let reply = t.reader_b.request("GET", &source(&t.p1, &doc), None);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body.as_bytes(), P1_TEXT.as_bytes(), "byte for byte");
    assert_eq!(
        reply.body.lines().nth(3),
        Some("ALPHA731 được xử lý sau 24 giờ.")
    );
    for (name, expected) in [
        ("content-type", "text/markdown; charset=utf-8".to_owned()),
        (
            "content-disposition",
            "attachment; filename=\"payment.md\"; filename*=UTF-8''payment.md".to_owned(),
        ),
        ("x-rag-revision", revision.clone()),
        ("x-rag-sha256", sha256_hex(P1_TEXT.as_bytes())),
        ("etag", quoted(&etag)),
        ("x-content-type-options", "nosniff".to_owned()),
        ("cache-control", "no-store".to_owned()),
    ] {
        assert_eq!(reply.header(name), Some(expected.as_str()), "{name}");
    }
    let content_length: usize = reply
        .header("content-length")
        .and_then(|value| value.parse().ok())
        .expect("content-length");
    assert_eq!(content_length, P1_TEXT.len());
}

#[test]
fn document_writes_keep_the_origin_and_csrf_rules() {
    let t = team();
    let body = json!({ "path": PATH, "content": P1_TEXT }).to_string();
    let mut no_csrf = Browser::dev(t.lab.addr);
    no_csrf.session = t.editor_a.session.clone();
    let reply = no_csrf.request("POST", &documents(&t.p1), Some(&body));
    assert_eq!(
        (reply.status, reply.code().as_str()),
        (403, "csrf_rejected")
    );

    let mut foreign = Browser::dev(t.lab.addr);
    foreign.session = t.editor_a.session.clone();
    foreign.csrf = t.editor_a.csrf.clone();
    foreign.origin = "http://evil.example".to_owned();
    let reply = foreign.request("POST", &documents(&t.p1), Some(&body));
    assert_eq!(
        (reply.status, reply.code().as_str()),
        (403, "origin_rejected")
    );

    let anonymous = Browser::dev(t.lab.addr);
    let reply = anonymous.request("GET", &document(&t.p1, "x"), None);
    assert_eq!(
        (reply.status, reply.code().as_str()),
        (401, "unauthenticated")
    );
    assert_eq!(t.lab.count("SELECT count(*) FROM documents"), 0);
}

#[test]
fn a_new_draft_starts_from_the_published_head() {
    let t = team();
    let (doc, draft_id, _) = create_ok(&t.editor_a, &t.p1, P1_TEXT);
    // Before the first publication there is no head to start from.
    let early = t
        .editor_e
        .request("POST", &new_draft(&t.p1, &doc), Some("{}"));
    assert_eq!(
        (early.status, early.code().as_str()),
        (400, "content_required")
    );
    let revision = publish(&t.editor_a, &t.p1, &doc, &draft_id);

    let reply = t
        .editor_e
        .request("POST", &new_draft(&t.p1, &doc), Some("{}"));
    assert_eq!(reply.status, 201, "{}", reply.body);
    let second = reply.json()["draft"].clone();
    assert_eq!(second["base_revision_id"], revision.as_str());
    assert_eq!(
        reply.header("etag"),
        Some(quoted(second["etag"].as_str().expect("etag")).as_str())
    );
    let id = second["id"].as_str().expect("id");
    let opened = t.editor_e.request("GET", &draft(&t.p1, id), None);
    assert_eq!(opened.json()["content"], P1_TEXT);

    // Readers cannot start drafts; other projects cannot see the document.
    let reader = t
        .reader_b
        .request("POST", &new_draft(&t.p1, &doc), Some("{}"));
    assert_eq!(
        (reader.status, reader.code().as_str()),
        (403, "role_required")
    );
    let elsewhere = t
        .editor_a
        .request("POST", &new_draft(&t.p2, &doc), Some("{}"));
    assert_not_found(&elsewhere, "P1 document via P2");
}

#[test]
fn publishing_over_http_is_conditional_and_safe_to_retry() {
    let t = team();
    let (doc, draft_id, _) = create_ok(&t.editor_a, &t.p1, P1_TEXT);
    let etag = t
        .editor_a
        .request("GET", &document(&t.p1, &doc), None)
        .header("etag")
        .expect("etag")
        .to_owned();
    let body = json!({ "draft_id": draft_id }).to_string();
    let post = |who: &Browser<'_>, headers: &[(&str, &str)], body: &str| {
        who.request_with("POST", &publish_path(&t.p1, &doc), headers, Some(body))
    };
    let no_key = post(&t.editor_a, &[("If-Match", &etag)], &body);
    assert_eq!(
        (no_key.status, no_key.code().as_str()),
        (400, "idempotency_key_required")
    );
    let no_condition = post(&t.editor_a, &[("Idempotency-Key", "http-key-0001")], &body);
    assert_eq!(
        (no_condition.status, no_condition.code().as_str()),
        (428, "precondition_required")
    );

    // Accepted; the reply is "lost" and the same request is sent again.
    let headers = [
        ("If-Match", etag.as_str()),
        ("Idempotency-Key", "http-key-0001"),
    ];
    let first = post(&t.editor_a, &headers, &body);
    assert_eq!(first.status, 202, "{}", first.body);
    let job_id = first.json()["job"]["id"].as_str().expect("id").to_owned();
    assert_eq!(
        first.header("location"),
        Some(format!("/api/v1/projects/{}/jobs/{job_id}", t.p1).as_str())
    );
    let again = post(&t.editor_a, &headers, &body);
    assert_eq!(again.status, 202, "{}", again.body);
    assert_eq!(again.json()["job"]["id"], job_id.as_str());
    assert_eq!(again.json()["replayed"], true);
    let job = wait_job(&t.editor_a, first.header("location").expect("location"));
    assert_eq!(job["state"], "published");
    let r1 = job["revision_id"].as_str().expect("revision").to_owned();
    let late = post(&t.editor_a, &headers, &body);
    assert_eq!(
        (late.status, late.json()["job"]["state"].as_str()),
        (202, Some("published"))
    );
    assert_eq!(late.json()["job"]["id"], job_id.as_str());
    let other = json!({ "draft_id": "another" }).to_string();
    let reused = post(&t.editor_a, &headers, &other);
    assert_eq!(
        (reused.status, reused.code().as_str()),
        (409, "idempotency_key_reused")
    );

    // Two editors start from r1; A publishes first.
    let start = |who: &Browser<'_>| {
        let reply = who.request("POST", &new_draft(&t.p1, &doc), Some("{}"));
        assert_eq!(reply.status, 201, "{}", reply.body);
        (
            reply.json()["draft"]["id"].as_str().expect("id").to_owned(),
            reply.header("etag").expect("etag").to_owned(),
        )
    };
    let (da, da_tag) = start(&t.editor_a);
    let (de, de_tag) = start(&t.editor_e);
    assert_eq!(
        save(
            &t.editor_a,
            &t.p1,
            &da,
            Some(&da_tag),
            &P1_TEXT.replace("24", "48")
        )
        .status,
        200
    );
    assert_eq!(
        save(
            &t.editor_e,
            &t.p1,
            &de,
            Some(&de_tag),
            &P1_TEXT.replace("24", "36")
        )
        .status,
        200
    );
    let etag1 = t
        .editor_a
        .request("GET", &document(&t.p1, &doc), None)
        .header("etag")
        .expect("etag")
        .to_owned();
    let ra = publish(&t.editor_a, &t.p1, &doc, &da);
    let etag2 = t
        .editor_e
        .request("GET", &document(&t.p1, &doc), None)
        .header("etag")
        .expect("etag")
        .to_owned();
    let e_body = json!({ "draft_id": de, "base_revision_id": r1 }).to_string();
    let stale = post(
        &t.editor_e,
        &[("If-Match", &etag1), ("Idempotency-Key", "http-key-e001")],
        &e_body,
    );
    assert_eq!(
        (stale.status, stale.code().as_str()),
        (412, "etag_mismatch")
    );
    assert_eq!(stale.header("etag"), Some(etag2.as_str()));
    let moved = post(
        &t.editor_e,
        &[("If-Match", &etag2), ("Idempotency-Key", "http-key-e002")],
        &e_body,
    );
    assert_eq!((moved.status, moved.code().as_str()), (409, "base_changed"));
    assert_eq!(moved.json()["error"]["head_revision_id"], ra.as_str());
    assert_eq!(moved.header("etag"), Some(etag2.as_str()));
    // E's draft is untouched, ready to be redone on the new head.
    let kept = t.editor_e.request("GET", &draft(&t.p1, &de), None);
    assert_eq!(kept.json()["content"], P1_TEXT.replace("24", "36").as_str());

    // Jobs are shown to their requester and project admins only.
    let location = format!("/api/v1/projects/{}/jobs/{job_id}", t.p1);
    assert_eq!(t.admin1.request("GET", &location, None).status, 200);
    assert_not_found(&t.editor_e.request("GET", &location, None), "other editor");
    assert_not_found(&t.reader_b.request("GET", &location, None), "reader");
    assert_eq!(t.lab.count("SELECT count(*) FROM jobs"), 2);
    assert_eq!(t.lab.count("SELECT count(*) FROM revisions"), 2);
}

/// L13-T02 over REST: whoever asked for a job, or a project admin, stops it
/// while it is not finished; nobody else learns that it exists.
#[test]
fn a_waiting_job_is_cancelled_by_its_requester_and_what_is_served_stays() {
    let t = team();
    let (doc, draft_id, _) = create_ok(&t.editor_a, &t.p1, P1_TEXT);
    let revision = publish(&t.editor_a, &t.p1, &doc, &draft_id);
    let job: String = t
        .lab
        .store()
        .read(|conn| Ok(conn.query_row("SELECT id FROM jobs", [], |r| r.get(0))?))
        .expect("job");
    let location = format!("/api/v1/projects/{}/jobs/{job}", t.p1);
    let cancel = |who: &Browser<'_>| who.request("POST", &format!("{location}/cancel"), None);

    let finished = cancel(&t.editor_a);
    assert_eq!(
        (finished.status, finished.code().as_str()),
        (409, "job_finished")
    );
    // The worker has just gone idle and is not told about this change: the
    // job waits until its next look, two seconds later.
    t.lab
        .store()
        .write(|tx| {
            tx.execute("UPDATE jobs SET state = 'queued'", [])?;
            Ok(())
        })
        .expect("queued");
    assert_not_found(&cancel(&t.editor_e), "other editor");
    assert_not_found(&cancel(&t.reader_b), "reader");
    assert_not_found(&cancel(&t.admin2), "admin of another project");
    let cancelled = cancel(&t.editor_a);
    assert_eq!(cancelled.status, 200, "{}", cancelled.body);
    assert_eq!(cancelled.json()["job"]["state"], "cancelled");
    let again = cancel(&t.admin1);
    assert_eq!(
        (again.status, &again.json()["job"]["state"]),
        (200, &json!("cancelled"))
    );
    let seen = t.editor_a.request("GET", &location, None).json();
    assert_eq!(seen["job"]["error_code"], "cancelled_on_request");
    let head = t
        .editor_a
        .request("GET", &document(&t.p1, &doc), None)
        .json();
    assert_eq!(head["document"]["head"]["revision_id"], revision.as_str());
    assert_eq!(
        t.lab
            .count("SELECT count(*) FROM audit WHERE action = 'job.cancel' AND result = 'ok'"),
        1
    );
}

/// L03-T03 over REST: the hit cites the published revision, line 4 of the
/// CRLF file, with a Hub URL that opens those exact bytes; other projects,
/// outsiders and drafts give nothing; a superseded revision is history.
#[test]
fn search_over_http_cites_the_revision_and_opens_its_source() {
    let t = team();
    let (doc, draft_id, _) = create_ok(&t.editor_a, &t.p1, P1_TEXT);
    let r1 = publish(&t.editor_a, &t.p1, &doc, &draft_id);
    let (doc2, draft2, _) = create_ok(&t.editor_a, &t.p2, P2_TEXT);
    publish(&t.editor_a, &t.p2, &doc2, &draft2);

    let reply = search(&t.reader_b, &t.p1, json!({ "query": "ALPHA731" }));
    assert_eq!(reply.status, 200, "{}", reply.body);
    let body = reply.json();
    assert_eq!(body["status"], "ok");
    assert_eq!(body["mode_used"], "keyword");
    assert!(body["snapshot"].is_string());
    let hit = &body["hits"][0];
    assert_eq!(hit["doc_id"], doc.as_str());
    assert_eq!(hit["revision"], r1.as_str());
    assert_eq!(hit["path"], PATH);
    assert_eq!(hit["section_path"], "Đối soát > Nội bộ");
    assert_eq!(hit["locator"], json!({ "line_start": 4, "line_end": 4 }));
    assert_eq!(hit["excerpt"], "ALPHA731 được xử lý sau 24 giờ.");
    let url = hit["source_url"].as_str().expect("url");
    let prefix = format!(
        "{}/api/v1/projects/{}/documents/{doc}/revisions/{r1}/source",
        t.reader_b.origin, t.p1
    );
    assert_eq!(url, format!("{prefix}#L4-L4"));

    // The link opens the exact bytes of that revision, for this reader.
    let path = url
        .strip_prefix(&t.reader_b.origin)
        .and_then(|rest| rest.split('#').next())
        .expect("path");
    let opened = t.reader_b.request("GET", path, None);
    assert_eq!(opened.status, 200, "{}", opened.body);
    assert_eq!(opened.body, P1_TEXT);
    assert_eq!(opened.header("x-rag-revision"), Some(r1.as_str()));
    assert!(
        opened
            .header("content-disposition")
            .expect("disposition")
            .starts_with("attachment")
    );
    // Not for people outside P1, nor through P2, nor for a made-up revision.
    assert_not_found(&t.reader_c.request("GET", path, None), "outsider");
    assert_not_found(
        &t.editor_a.request("GET", &path.replace(&t.p1, &t.p2), None),
        "P1 revision via P2",
    );
    assert_not_found(
        &t.reader_b.request("GET", &path.replace(&r1, &doc), None),
        "unknown revision",
    );

    // Unaccented words find it; P2's text never shows up in P1.
    let plain = search(
        &t.reader_b,
        &t.p1,
        json!({ "query": "xu ly sau 24 gio", "k": 10 }),
    );
    assert_eq!(plain.json()["hits"][0]["doc_id"], doc.as_str());
    let other = search(&t.reader_b, &t.p1, json!({ "query": "BRAVO942", "k": 10 }));
    assert_eq!(
        (other.json()["status"].clone(), other.json()["hits"].clone()),
        (json!("no_match"), json!([]))
    );
    // An outsider is told nothing about P1, and the denial is audited.
    assert_not_found(
        &search(&t.reader_c, &t.p1, json!({ "query": "ALPHA731" })),
        "outsider search",
    );

    // Bad requests are refused with a stable code; unknown fields too.
    for (body, code) in [
        (json!({ "query": "" }), "query_required"),
        (json!({ "query": "ALPHA731", "k": 0 }), "invalid_k"),
        (json!({ "query": "ALPHA731", "k": 11 }), "invalid_k"),
        (
            json!({ "query": "ALPHA731", "mode": "vector" }),
            "invalid_mode",
        ),
        (json!({ "query": ")( * :" }), "query_has_no_terms"),
        (
            json!({ "query": "ALPHA731", "project_id": t.p2 }),
            "invalid_request",
        ),
        (json!({ "query": "x".repeat(513) }), "query_too_long"),
    ] {
        let reply = search(&t.reader_b, &t.p1, body.clone());
        assert_eq!(
            (reply.status, reply.code()),
            (400, code.to_owned()),
            "{body}"
        );
    }
    let hybrid = search(
        &t.reader_b,
        &t.p1,
        json!({ "query": "ALPHA731", "mode": "hybrid" }),
    );
    // LAN08 (from L07): an explicit hybrid search is refused while no model
    // is published, never answered by keywords as if it were hybrid.
    assert_eq!(
        (hybrid.status, hybrid.code()),
        (503, "hybrid_unavailable".to_owned()),
        "{}",
        hybrid.body
    );
    let auto = search(&t.reader_b, &t.p1, json!({ "query": "ALPHA731" }));
    assert_eq!(auto.json()["mode_used"], "keyword");
    assert_eq!(auto.json()["warnings"], json!([]));

    // A new head replaces the old one in search; the old link is history.
    let reply = t.editor_a.request(
        "POST",
        &new_draft(&t.p1, &doc),
        Some(&json!({ "content": P1_TEXT.replace("24 giờ", "48 giờ") }).to_string()),
    );
    assert_eq!(reply.status, 201, "{}", reply.body);
    let draft_v2 = reply.json()["draft"]["id"].as_str().expect("id").to_owned();
    let r2 = publish(&t.editor_a, &t.p1, &doc, &draft_v2);
    let again = search(&t.reader_b, &t.p1, json!({ "query": "ALPHA731" }));
    let hit = &again.json()["hits"][0];
    assert_eq!(hit["revision"], r2.as_str());
    assert_eq!(hit["excerpt"], "ALPHA731 được xử lý sau 48 giờ.");
    let stale = t.reader_b.request("GET", path, None);
    assert_eq!(
        (stale.status, stale.code().as_str()),
        (409, "revision_superseded")
    );
    let history = t.editor_a.request("GET", path, None);
    assert_eq!((history.status, history.body.as_str()), (200, P1_TEXT));

    // The query text is in neither the audit nor the jobs or outbox.
    let marker = "ZQX81 truy van rieng";
    search(&t.reader_b, &t.p1, json!({ "query": marker }));
    search(&t.reader_c, &t.p1, json!({ "query": marker }));
    let dump: String = t
        .lab
        .store()
        .read(|conn| {
            let mut out = String::new();
            for sql in [
                "SELECT coalesce(request_id,'') || action || coalesce(project_id,'') || coalesce(object_id,'') || coalesce(revision_id,'') || coalesce(reason,'') FROM audit",
                "SELECT coalesce(payload,'') FROM outbox",
                "SELECT coalesce(error_code,'') FROM jobs",
            ] {
                let mut stmt = conn.prepare(sql)?;
                for row in stmt.query_map([], |row| row.get::<_, String>(0))? {
                    out.push_str(&row?);
                }
            }
            Ok(out)
        })
        .expect("dump");
    assert!(
        !dump.contains("ZQX81") && !dump.contains("truy van rieng"),
        "query stored"
    );
    assert!(
        t.lab
            .count("SELECT count(*) FROM audit WHERE action = 'search' AND result = 'denied'")
            >= 2,
        "outsider searches are audited"
    );
}

// ------------------------------------------------------ L03-T04 / K03 ----

const BEFORE: &str = "2026-12-31T23:59:59Z";
const AT: &str = "2027-01-01T00:00:00Z";
const LATER: &str = "2027-03-01T00:00:00Z";

fn retention(hours: u32, code: &str) -> String {
    format!(
        "# Lưu kết quả\n\n## Thời hạn\nGiữ kết quả của cùng Idempotency-Key trong {hours} giờ ({code}).\n"
    )
}

/// Creates `path` through REST and publishes it unless `draft_only`.
fn doc_at(who: &Browser<'_>, project: &str, path: &str, text: &str, draft_only: bool) -> String {
    let reply = create(who, project, json!({ "path": path, "content": text }));
    assert_eq!(reply.status, 201, "{}", reply.body);
    let doc = reply.json()["document"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let draft = reply.json()["draft"]["id"].as_str().expect("id").to_owned();
    if !draft_only {
        publish(who, project, &doc, &draft);
    }
    doc
}

/// A rule relation from the admin fixture (no screen before L12).
#[allow(clippy::too_many_arguments)]
fn approve(
    lab: &Lab,
    admin: &str,
    project: &str,
    rule: &str,
    doc: &str,
    from: &str,
    supersedes: Option<&str>,
    requires: &[&str],
    origin: rules::Origin,
) -> String {
    let (admin, project, rule, doc, from) = (
        admin.to_owned(),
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
                "SELECT id, login, display_name FROM users WHERE login = ?1",
                [&admin],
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
        .expect("store")
        .expect("approve")
        .id
}

/// (status, documents in order, truncated, body).
fn found(
    who: &Browser<'_>,
    project: &str,
    query: &str,
    k: u32,
) -> (String, Vec<String>, bool, Value) {
    let reply = search(who, project, json!({ "query": query, "k": k }));
    assert_eq!(reply.status, 200, "{}", reply.body);
    let body = reply.json();
    let mut docs: Vec<String> = Vec::new();
    for hit in body["hits"].as_array().expect("hits") {
        let doc = hit["doc_id"].as_str().expect("doc").to_owned();
        if !docs.contains(&doc) {
            docs.push(doc);
        }
    }
    (
        body["status"].as_str().expect("status").to_owned(),
        docs,
        body["truncated"].as_bool().expect("truncated"),
        body,
    )
}

/// Withdraws through REST as `who` and waits for the cleanup job.
fn withdraw_over_rest(who: &Browser<'_>, project: &str, doc: &str) {
    let meta = who.request("GET", &document(project, doc), None);
    let etag = meta.header("etag").expect("etag").to_owned();
    let reply = who.request_with(
        "POST",
        &format!("{}/withdraw", document(project, doc)),
        &[("If-Match", &etag)],
        Some(&json!({ "reason": "lab: thu hồi" }).to_string()),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.json()["document"]["state"], "withdrawn");
    if let Some(job) = reply.json()["job"]["id"].as_str() {
        let job = wait_job(who, &format!("/api/v1/projects/{project}/jobs/{job}"));
        assert_eq!(job["state"], "published", "{job}");
    }
}

#[test]
fn k03_rules_switch_at_midnight_utc_survive_a_restart_and_never_fall_back() {
    let mut t = team();
    let a = doc_at(
        &t.admin1,
        &t.p1,
        "policy/v1.md",
        &retention(24, "RET1"),
        false,
    );
    let b = doc_at(
        &t.admin1,
        &t.p1,
        "policy/v2.md",
        &retention(48, "RET1"),
        false,
    );
    let va = approve(
        &t.lab,
        "admin1",
        &t.p1,
        "retention",
        &a,
        "2026-01-01T00:00:00Z",
        None,
        &[],
        rules::Origin::Approved,
    );
    approve(
        &t.lab,
        "admin1",
        &t.p1,
        "retention",
        &b,
        AT,
        Some(&va),
        &[],
        rules::Origin::Approved,
    );
    let revisions = t.lab.count("SELECT count(*) FROM revisions");

    t.lab.clock(Some(BEFORE));
    assert_eq!(
        found(&t.reader_b, &t.p1, "RET1", 10).1,
        std::slice::from_ref(&a)
    );
    t.lab.clock(Some(AT));
    let (status, docs, _, body) = found(&t.reader_b, &t.p1, "RET1", 10);
    assert_eq!((status.as_str(), docs), ("ok", vec![b.clone()]));
    assert!(
        body["hits"][0]["excerpt"]
            .as_str()
            .expect("excerpt")
            .contains("48 giờ")
    );
    assert_eq!(
        t.lab.count("SELECT count(*) FROM revisions"),
        revisions,
        "no publish at the boundary"
    );

    // The same answer after a restart, from the store alone.
    t.lab.restart();
    let reader = t.lab.signed_in("readerb");
    let admin = t.lab.signed_in("admin1");
    t.lab.clock(Some(AT));
    assert_eq!(
        found(&reader, &t.p1, "RET1", 10).1,
        std::slice::from_ref(&b)
    );
    // The system clock decides when no test clock is set.
    t.lab.clock(None);
    let today: String = t
        .lab
        .store()
        .read(|conn| {
            conn.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ', 'now')", [], |row| {
                row.get(0)
            })
            .map_err(rag_store::StoreError::from)
        })
        .expect("now");
    let expected = if today.as_str() < AT { &a } else { &b };
    assert_eq!(
        found(&reader, &t.p1, "RET1", 10).1,
        std::slice::from_ref(expected)
    );

    // B withdrawn, no replacement: A does not come back.
    withdraw_over_rest(&admin, &t.p1, &b);
    t.lab.clock(Some(LATER));
    let (status, docs, truncated, _) = found(&reader, &t.p1, "RET1", 10);
    assert_eq!(
        (status.as_str(), docs.len(), truncated),
        ("no_match", 0, false)
    );
    t.lab.clock(Some(BEFORE));
    assert_eq!(found(&reader, &t.p1, "RET1", 10).1, [a]);
}

#[test]
fn k03_drafts_channels_conflicts_and_required_exceptions_over_rest() {
    let t = team();
    let p1 = t.p1.clone();
    let approved = rules::Origin::Approved;
    t.lab.clock(Some(LATER));

    // A draft replacement does not retire A.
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
        "admin1",
        &p1,
        "r2",
        &a2,
        "2026-01-01T00:00:00Z",
        None,
        &[],
        approved,
    );
    approve(
        &t.lab,
        "admin1",
        &p1,
        "r2",
        &b2,
        AT,
        Some(&va2),
        &[],
        approved,
    );
    assert_eq!(found(&t.reader_b, &p1, "DRF2", 10).1, [a2]);

    // Internal readers get the replacement even when A was shared with a
    // cloud channel and B was not (the cloud side is checked at the
    // service level until L05 brings channel credentials).
    let a3 = doc_at(
        &t.admin1,
        &p1,
        "policy/chan-a.md",
        &retention(24, "CHN3"),
        false,
    );
    let b3 = doc_at(
        &t.admin1,
        &p1,
        "policy/chan-b.md",
        &retention(48, "CHN3"),
        false,
    );
    let shared = a3.clone();
    t.lab
        .store()
        .write(move |tx| {
            tx.execute(
                "UPDATE documents SET classification = 'cloud_allowed',
                                      allowed_channels = '[\"claude_cloud\"]' WHERE id = ?1",
                [&shared],
            )
            .map_err(rag_store::StoreError::from)
        })
        .expect("share");
    let va3 = approve(
        &t.lab,
        "admin1",
        &p1,
        "r3",
        &a3,
        "2026-01-01T00:00:00Z",
        None,
        &[],
        approved,
    );
    approve(
        &t.lab,
        "admin1",
        &p1,
        "r3",
        &b3,
        AT,
        Some(&va3),
        &[],
        approved,
    );
    assert_eq!(found(&t.reader_b, &p1, "CHN3", 10).1, [b3]);

    // Migrated data in conflict: both sources and `conflict`, or nothing.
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
    approve(&t.lab, "admin1", &p1, "r5", &b5, AT, None, &[], approved);
    approve(
        &t.lab,
        "admin1",
        &p1,
        "r5",
        &c5,
        AT,
        None,
        &[],
        rules::Origin::Migrated,
    );
    let (status, mut docs, _, _) = found(&t.reader_b, &p1, "CNF5", 3);
    docs.sort();
    let mut both = vec![b5.clone(), c5.clone()];
    both.sort();
    assert_eq!((status.as_str(), docs), ("conflict", both));
    let (status, docs, truncated, body) = found(&t.reader_b, &p1, "CNF5", 1);
    assert_eq!(
        (status.as_str(), docs.len(), truncated),
        ("insufficient_evidence", 0, true)
    );
    assert_eq!(body["warnings"], json!(["group_truncated"]));

    // A rule with its required exception: together, or not at all.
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
    approve(&t.lab, "admin1", &p1, "r6", &b6, AT, None, &[&d6], approved);
    let (status, docs, _, body) = found(&t.reader_b, &p1, "REQ6", 3);
    assert_eq!(
        (status.as_str(), docs),
        ("ok", vec![b6.clone(), d6.clone()])
    );
    assert_eq!(body["hits"][1]["relation"], "required_by");
    assert_eq!(body["hits"][1]["related_doc_id"], b6.as_str());
    assert!(body["hits"][0].get("relation").is_none());
    withdraw_over_rest(&t.admin1, &p1, &d6);
    let (status, docs, truncated, _) = found(&t.reader_b, &p1, "REQ6", 3);
    assert_eq!(
        (status.as_str(), docs.len(), truncated),
        ("no_match", 0, false)
    );
}

// ------------------------------------------- L03-T05 / LAN at API level ----

fn status_path(project: &str) -> String {
    format!("/api/v1/projects/{project}/status")
}

fn chunk_path(project: &str, snapshot: &str, chunk: &str) -> String {
    format!("/api/v1/projects/{project}/snapshots/{snapshot}/chunks/{chunk}")
}

fn user_id(who: &Browser<'_>) -> String {
    let me = who.request("GET", "/api/v1/me", None);
    me.json()["user"]["id"].as_str().expect("id").to_owned()
}

fn text(value: &Value) -> String {
    value.as_str().expect("string").to_owned()
}

/// Creates and publishes `path` in `project`; returns (document, revision).
fn publish_at(
    who: &Browser<'_>,
    project: &str,
    path: &str,
    content: &str,
    restricted: bool,
) -> (String, String) {
    let reply = create(
        who,
        project,
        json!({ "path": path, "content": content, "restricted": restricted }),
    );
    assert_eq!(reply.status, 201, "{}", reply.body);
    let doc = text(&reply.json()["document"]["id"]);
    let draft = text(&reply.json()["draft"]["id"]);
    let revision = publish(who, project, &doc, &draft);
    (doc, revision)
}

/// LAN02: B keeps reading v1 while A's v2 is only saved; once the job
/// publishes it, a new search answers 48 giờ from a new snapshot and the
/// same source, the old snapshot says "search again", and P2 is untouched.
/// Every citation is a Hub URL and a logical path, never a path on A's disk.
#[test]
fn lan02_a_saved_draft_stays_unseen_until_its_job_publishes_a_new_snapshot() {
    let t = team();
    let (doc, d1, _) = create_ok(&t.editor_a, &t.p1, P1_TEXT);
    let r1 = publish(&t.editor_a, &t.p1, &doc, &d1);
    let (doc2, d2, _) = create_ok(&t.editor_a, &t.p2, P2_TEXT);
    publish(&t.editor_a, &t.p2, &doc2, &d2);

    let status = t.reader_b.request("GET", &status_path(&t.p1), None);
    assert_eq!(status.status, 200, "{}", status.body);
    let st = status.json();
    let s1 = text(&st["snapshot"]);
    assert_eq!(
        (
            st["documents"].clone(),
            st["fresh"].clone(),
            st["contract"].clone()
        ),
        (json!(1), json!(true), json!("rag-studio/retrieval@1"))
    );
    let first = search(&t.reader_b, &t.p1, json!({ "query": "ALPHA731" })).json();
    assert_eq!(first["snapshot"], s1.as_str());
    let hit = first["hits"][0].clone();
    assert_eq!(hit["revision"], r1.as_str());
    assert_eq!(hit["excerpt"], "ALPHA731 được xử lý sau 24 giờ.");
    let c1 = text(&hit["chunk_id"]);
    let window = t
        .reader_b
        .request("GET", &chunk_path(&t.p1, &s1, &c1), None);
    assert_eq!(window.status, 200, "{}", window.body);
    let w = window.json();
    assert_eq!(w["text"], "ALPHA731 được xử lý sau 24 giờ.");
    assert_eq!(w["locator"], json!({ "line_start": 4, "line_end": 4 }));
    assert_eq!(
        (w["revision"].clone(), w["path"].clone()),
        (json!(r1), json!(PATH))
    );
    assert_eq!(w["next_cursor"], Value::Null);
    // Only `cursor` is accepted, once, and only one this Hub issued.
    for (query, code) in [
        ("?cursor=12.99999999999.00", "invalid_cursor"),
        ("?cursor=a&cursor=b", "invalid_cursor"),
        ("?path=C:/kb/payment.md", "unknown_parameter"),
    ] {
        let reply = t.reader_b.request(
            "GET",
            &format!("{}{query}", chunk_path(&t.p1, &s1, &c1)),
            None,
        );
        assert_eq!(
            (reply.status, reply.code()),
            (400, code.to_owned()),
            "{query}"
        );
    }
    // Citations: the Hub's own URL and the logical path only.
    for url in [&hit["source_url"], &w["source_url"]] {
        let url = url.as_str().expect("url");
        assert!(
            url.starts_with(&format!(
                "{}/api/v1/projects/{}/documents/{doc}/revisions/{r1}/source#L4-L4",
                t.reader_b.origin, t.p1
            )),
            "{url}"
        );
    }
    for body in [first.to_string(), w.to_string()] {
        for local in [":\\\\", ":/", "file:", "\\\\\\\\"] {
            let without_scheme = body.replace(&t.reader_b.origin, "");
            assert!(!without_scheme.contains(local), "{local} in {body}");
        }
    }
    // A path on the editor's machine cannot become a document path.
    for path in [
        "C:/Users/editora/kb/payment.md",
        "D:\\kb\\payment.md",
        "/home/editora/kb/payment.md",
        "file:///C:/kb/payment.md",
        "//fileserver/kb/payment.md",
    ] {
        let reply = create(&t.editor_a, &t.p1, json!({ "path": path, "content": "x" }));
        assert_eq!(
            (reply.status, reply.code().as_str()),
            (400, "path_outside_project"),
            "{path}"
        );
    }

    // A saves v2 without publishing: B still reads v1 at the same snapshot.
    let started = t
        .editor_a
        .request("POST", &new_draft(&t.p1, &doc), Some("{}"));
    assert_eq!(started.status, 201, "{}", started.body);
    let v2 = text(&started.json()["draft"]["id"]);
    let tag = started.header("etag").expect("etag").to_owned();
    let saved = save(
        &t.editor_a,
        &t.p1,
        &v2,
        Some(&tag),
        &P1_TEXT.replace("24 giờ", "48 giờ"),
    );
    assert_eq!(saved.status, 200, "{}", saved.body);
    let still = search(&t.reader_b, &t.p1, json!({ "query": "ALPHA731" })).json();
    assert_eq!(
        (
            still["snapshot"].clone(),
            still["hits"][0]["excerpt"].clone()
        ),
        (json!(s1), json!("ALPHA731 được xử lý sau 24 giờ."))
    );
    assert_eq!(
        t.reader_b
            .request("GET", &chunk_path(&t.p1, &s1, &c1), None)
            .status,
        200
    );
    let unseen = search(&t.reader_b, &t.p1, json!({ "query": "48 gio", "k": 10 })).json();
    assert!(
        !unseen.to_string().contains("48 giờ"),
        "the draft leaked: {unseen}"
    );

    // A publishes: a new search answers 48 giờ, new snapshot, same source.
    let r2 = publish(&t.editor_a, &t.p1, &doc, &v2);
    let after = search(&t.reader_b, &t.p1, json!({ "query": "ALPHA731" })).json();
    let s2 = text(&after["snapshot"]);
    assert_ne!(s2, s1);
    let hit2 = after["hits"][0].clone();
    assert_eq!(
        (
            hit2["doc_id"].clone(),
            hit2["path"].clone(),
            hit2["revision"].clone()
        ),
        (json!(doc), json!(PATH), json!(r2))
    );
    assert_eq!(hit2["excerpt"], "ALPHA731 được xử lý sau 48 giờ.");
    let old = t
        .reader_b
        .request("GET", &chunk_path(&t.p1, &s1, &c1), None);
    assert_eq!((old.status, old.code().as_str()), (409, "stale_snapshot"));
    let fresh = t.reader_b.request(
        "GET",
        &chunk_path(&t.p1, &s2, &text(&hit2["chunk_id"])),
        None,
    );
    assert_eq!(fresh.status, 200, "{}", fresh.body);
    assert_eq!(fresh.json()["text"], "ALPHA731 được xử lý sau 48 giờ.");
    assert_eq!(
        t.reader_b.request("GET", &status_path(&t.p1), None).json()["snapshot"],
        s2.as_str()
    );

    // P2 still answers 10 phút to its own reader.
    let p2 = search(&t.reader_c, &t.p2, json!({ "query": "BRAVO942" })).json();
    assert_eq!(p2["hits"][0]["excerpt"], "BRAVO942 được xử lý sau 10 phút.");
}

/// LAN03 (with `publishing_over_http_is_conditional_and_safe_to_retry` and
/// the process test of a Hub killed during a job): the editor who lost the
/// race redoes the change on the new head; a lost reply is sent again with
/// the same key; both approved changes are in the final revision, once.
#[test]
fn lan03_the_editor_who_lost_redoes_the_change_on_the_new_head_and_nothing_is_lost() {
    let t = team();
    let (doc, d1, _) = create_ok(&t.editor_a, &t.p1, P1_TEXT);
    let r1 = publish(&t.editor_a, &t.p1, &doc, &d1);
    let start = |who: &Browser<'_>| {
        let reply = who.request("POST", &new_draft(&t.p1, &doc), Some("{}"));
        assert_eq!(reply.status, 201, "{}", reply.body);
        (
            text(&reply.json()["draft"]["id"]),
            reply.header("etag").expect("etag").to_owned(),
        )
    };
    let extra = "\r\nNgoại lệ OMEGA303: hoàn tiền giữ kết quả 7 ngày.\r\n";
    let (da, ta) = start(&t.editor_a);
    let (de, te) = start(&t.editor_e);
    assert_eq!(
        save(
            &t.editor_a,
            &t.p1,
            &da,
            Some(&ta),
            &P1_TEXT.replace("24 giờ", "48 giờ")
        )
        .status,
        200
    );
    assert_eq!(
        save(
            &t.editor_e,
            &t.p1,
            &de,
            Some(&te),
            &format!("{P1_TEXT}{extra}")
        )
        .status,
        200
    );
    let ra = publish(&t.editor_a, &t.p1, &doc, &da);

    // E's publish on r1 is refused; E's draft is kept.
    let meta = t.editor_e.request("GET", &document(&t.p1, &doc), None);
    let etag = meta.header("etag").expect("etag").to_owned();
    let refused = t.editor_e.request_with(
        "POST",
        &publish_path(&t.p1, &doc),
        &[("If-Match", &etag), ("Idempotency-Key", "lan03-e-0001")],
        Some(&json!({ "draft_id": de, "base_revision_id": r1 }).to_string()),
    );
    assert_eq!(
        (refused.status, refused.code().as_str()),
        (409, "base_changed")
    );
    let kept = t.editor_e.request("GET", &draft(&t.p1, &de), None).json();
    assert!(text(&kept["content"]).contains("OMEGA303"));

    // E redoes the change on the new head; the reply is lost and the same
    // request is sent again: one job, one revision.
    let (dn, tn) = start(&t.editor_e);
    let head = t.editor_e.request("GET", &draft(&t.p1, &dn), None).json();
    let merged = format!("{}{extra}", text(&head["content"]));
    assert_eq!(
        save(&t.editor_e, &t.p1, &dn, Some(&tn), &merged).status,
        200
    );
    let etag = t
        .editor_e
        .request("GET", &document(&t.p1, &doc), None)
        .header("etag")
        .expect("etag")
        .to_owned();
    let body = json!({ "draft_id": dn, "base_revision_id": ra }).to_string();
    let headers = [
        ("If-Match", etag.as_str()),
        ("Idempotency-Key", "lan03-e-0002"),
    ];
    let lost = t
        .editor_e
        .request_with("POST", &publish_path(&t.p1, &doc), &headers, Some(&body));
    assert_eq!(lost.status, 202, "{}", lost.body);
    let again = t
        .editor_e
        .request_with("POST", &publish_path(&t.p1, &doc), &headers, Some(&body));
    assert_eq!(again.status, 202, "{}", again.body);
    assert_eq!(again.json()["replayed"], true);
    assert_eq!(again.json()["job"]["id"], lost.json()["job"]["id"]);
    let job = wait_job(&t.editor_e, lost.header("location").expect("location"));
    assert_eq!(job["state"], "published", "{job}");
    let re = text(&job["revision_id"]);

    // Both approved changes are served, from the same revision.
    for (query, needle) in [("ALPHA731", "48 giờ"), ("OMEGA303", "7 ngày")] {
        let found = search(&t.reader_b, &t.p1, json!({ "query": query })).json();
        let hit = &found["hits"][0];
        assert_eq!(hit["revision"], re.as_str(), "{query}");
        assert!(text(&hit["excerpt"]).contains(needle), "{query}: {hit}");
    }
    assert_eq!(t.lab.count("SELECT count(*) FROM revisions"), 3);
    assert_eq!(
        t.lab
            .count("SELECT count(*) FROM jobs WHERE state = 'published'"),
        3,
        "r1, A's and E's publish: the retry made no second job"
    );
}

/// LAN04: C (P2 only) gets nothing from P1 by any route; B gets nothing of
/// the document only a special group may read, nor anything through
/// another project's ids. A member of that group does read it.
#[test]
fn lan04_outsiders_and_restricted_documents_leave_no_trace_over_rest() {
    let t = team();
    let (doc, r1) = publish_at(&t.editor_a, &t.p1, PATH, P1_TEXT, false);
    let (secret, rs) = publish_at(
        &t.admin1,
        &t.p1,
        "secret/plan.md",
        "# Kế hoạch mật\n\n## Nhóm đặc biệt\nSIGMA555 chỉ nhóm đặc biệt được xem.\n",
        true,
    );
    let (doc2, _) = publish_at(&t.editor_a, &t.p2, PATH, P2_TEXT, false);
    // The special group: E only. (No group API yet: a store fixture.)
    let (p1, secret_id, e_id) = (t.p1.clone(), secret.clone(), user_id(&t.editor_e));
    t.lab
        .store()
        .write(move |tx| {
            tx.execute("INSERT INTO groups (id, name, created_at) VALUES ('g-special', 'nhom-dac-biet', '2026-12-19T00:00:00Z')", [])?;
            tx.execute(
                "INSERT INTO group_members (group_id, user_id, created_at) VALUES ('g-special', ?1, '2026-12-19T00:00:00Z')",
                [&e_id],
            )?;
            tx.execute(
                "INSERT INTO grants (id, project_id, document_id, group_id, permission, policy_rev, created_at)
                 VALUES ('gr-special', ?1, ?2, 'g-special', 'read', 1, '2026-12-19T00:00:00Z')",
                [&p1, &secret_id],
            )?;
            Ok(())
        })
        .expect("grant");

    let admin_view = search(&t.admin1, &t.p1, json!({ "query": "SIGMA555" })).json();
    let s = text(&admin_view["snapshot"]);
    let secret_chunk = text(&admin_view["hits"][0]["chunk_id"]);
    let b_view = search(&t.reader_b, &t.p1, json!({ "query": "ALPHA731" })).json();
    let p1_chunk = text(&b_view["hits"][0]["chunk_id"]);
    let p2_view = search(&t.reader_c, &t.p2, json!({ "query": "BRAVO942" })).json();
    let (s2, p2_chunk) = (
        text(&p2_view["snapshot"]),
        text(&p2_view["hits"][0]["chunk_id"]),
    );

    // The group member reads it: the denials below are about access only.
    let e_view = search(&t.editor_e, &t.p1, json!({ "query": "SIGMA555" })).json();
    assert_eq!(e_view["hits"][0]["doc_id"], secret.as_str());
    assert_eq!(
        t.editor_e
            .request("GET", &chunk_path(&t.p1, &s, &secret_chunk), None)
            .status,
        200
    );

    let secret_marks = [
        "SIGMA555",
        "secret/plan.md",
        "Kế hoạch mật",
        "Nhóm đặc biệt",
        secret.as_str(),
        rs.as_str(),
    ];
    let unknown = "00000000-0000-4000-8000-000000000000";
    let nowhere = t.reader_c.request("GET", &status_path(unknown), None);
    assert_not_found(&nowhere, "unknown project");

    // C tries P1 through every route: the same not found as a project
    // that does not exist.
    let c_routes = [
        ("GET", status_path(&t.p1), None),
        (
            "POST",
            format!("/api/v1/projects/{}/search", t.p1),
            Some(json!({ "query": "ALPHA731" }).to_string()),
        ),
        ("GET", chunk_path(&t.p1, &s, &p1_chunk), None),
        ("GET", document(&t.p1, &doc), None),
        ("GET", source(&t.p1, &doc), None),
        (
            "GET",
            format!("{}/revisions/{r1}/source", document(&t.p1, &doc)),
            None,
        ),
    ];
    for (method, path, body) in &c_routes {
        let reply = t.reader_c.request(method, path, body.as_deref());
        assert_not_found(&reply, path);
        assert_eq!(reply.json()["error"], nowhere.json()["error"], "{path}");
        for mark in ["ALPHA731", "24 giờ", PATH, doc.as_str(), r1.as_str()] {
            assert!(!reply.body.contains(mark), "{path} leaks {mark}");
        }
    }

    // B, a P1 reader outside the group: no hit, chunk, file or count.
    let mut b_replies = vec![
        search(&t.reader_b, &t.p1, json!({ "query": "SIGMA555" })),
        search(
            &t.reader_b,
            &t.p1,
            json!({ "query": "nhom dac biet ke hoach mat", "k": 10 }),
        ),
        t.reader_b.request("GET", &status_path(&t.p1), None),
    ];
    assert_eq!(b_replies[0].json()["status"], "no_match");
    assert_eq!(b_replies[0].json()["warnings"], json!([]));
    let b_status = b_replies[2].json();
    let a_status = t.admin1.request("GET", &status_path(&t.p1), None).json();
    assert_eq!(
        (b_status["documents"].clone(), a_status["documents"].clone()),
        (json!(1), json!(2))
    );
    for (path, what) in [
        (chunk_path(&t.p1, &s, &secret_chunk), "restricted chunk"),
        (document(&t.p1, &secret), "restricted document"),
        (source(&t.p1, &secret), "restricted file"),
        (
            format!("{}/revisions/{rs}/source", document(&t.p1, &secret)),
            "restricted revision",
        ),
        // Cross ids: P2's chunk and document through P1.
        (chunk_path(&t.p1, &s, &p2_chunk), "P2 chunk via P1"),
        (
            chunk_path(&t.p1, &s2, &p2_chunk),
            "P2 chunk and snapshot via P1",
        ),
        (document(&t.p1, &doc2), "P2 document via P1"),
        // And P1's chunk through P2, where B is nobody.
        (chunk_path(&t.p2, &s2, &p1_chunk), "P1 chunk via P2"),
    ] {
        let reply = t.reader_b.request("GET", &path, None);
        assert_not_found(&reply, what);
        b_replies.push(reply);
    }
    for reply in &b_replies {
        for mark in secret_marks {
            assert!(!reply.body.contains(mark), "B sees {mark}: {}", reply.body);
        }
        assert!(
            !reply.body.contains("BRAVO942"),
            "B sees P2: {}",
            reply.body
        );
    }
    assert!(
        t.lab.count("SELECT count(*) FROM audit WHERE action IN ('status', 'get_chunk') AND result = 'denied'") >= 3,
        "denied reads are audited"
    );
}

/// LAN06: withdrawing a document and revoking B both take effect on B's
/// next request; ids B kept from earlier answers no longer open, exactly
/// like ids that never existed. Others keep their own rights. (The check
/// just before an answer leaves is tested at the service level; devices
/// arrive with L05.)
#[test]
fn lan06_withdrawal_and_revocation_stop_the_next_read_and_old_ids_never_open() {
    let t = team();
    let (doc, _) = publish_at(&t.editor_a, &t.p1, PATH, P1_TEXT, false);
    publish_at(
        &t.editor_a,
        &t.p1,
        "ops/other.md",
        "# Khác\n\nOMEGA606 là quy trình khác.\n",
        false,
    );
    // B's earlier answers: ids, snapshot and link kept on B's side.
    let kept = search(&t.reader_b, &t.p1, json!({ "query": "ALPHA731" })).json();
    let (sa, ca) = (text(&kept["snapshot"]), text(&kept["hits"][0]["chunk_id"]));
    let link = text(&kept["hits"][0]["source_url"]);
    let link = link
        .strip_prefix(&t.reader_b.origin)
        .and_then(|rest| rest.split('#').next())
        .expect("path")
        .to_owned();
    assert_eq!(
        t.reader_b
            .request("GET", &chunk_path(&t.p1, &sa, &ca), None)
            .status,
        200
    );
    assert_eq!(t.reader_b.request("GET", &link, None).status, 200);

    withdraw_over_rest(&t.admin1, &t.p1, &doc);
    let now = text(&t.reader_b.request("GET", &status_path(&t.p1), None).json()["snapshot"]);
    let made_up = "c0000000000000000000000000000000";
    let never = t
        .reader_b
        .request("GET", &chunk_path(&t.p1, &now, made_up), None);
    assert_not_found(&never, "made-up chunk");
    for snapshot in [&sa, &now] {
        let reply = t
            .reader_b
            .request("GET", &chunk_path(&t.p1, snapshot, &ca), None);
        assert_not_found(&reply, "withdrawn chunk");
        assert_eq!(reply.json()["error"], never.json()["error"]);
    }
    assert_not_found(&t.reader_b.request("GET", &link, None), "withdrawn link");
    let gone = search(&t.reader_b, &t.p1, json!({ "query": "ALPHA731" })).json();
    assert_eq!(
        (gone["status"].clone(), gone["hits"].clone()),
        (json!("no_match"), json!([]))
    );
    assert_eq!(
        t.reader_b.request("GET", &status_path(&t.p1), None).json()["documents"],
        1
    );

    // B's answer for the other document, then B is removed from P1.
    let other = search(&t.reader_b, &t.p1, json!({ "query": "OMEGA606" })).json();
    let (so, co) = (
        text(&other["snapshot"]),
        text(&other["hits"][0]["chunk_id"]),
    );
    let b_id = user_id(&t.reader_b);
    let removed = t.admin1.request(
        "DELETE",
        &format!("/api/v1/projects/{}/members/{b_id}", t.p1),
        None,
    );
    assert_eq!(removed.status, 204, "{}", removed.body);
    for reply in [
        search(&t.reader_b, &t.p1, json!({ "query": "OMEGA606" })),
        t.reader_b.request("GET", &status_path(&t.p1), None),
        t.reader_b
            .request("GET", &chunk_path(&t.p1, &so, &co), None),
    ] {
        assert_not_found(&reply, "after revocation");
        assert!(!reply.body.contains("OMEGA606"));
    }

    // Others keep their own rights.
    let e = search(&t.editor_e, &t.p1, json!({ "query": "OMEGA606" })).json();
    assert_eq!(e["status"], "ok");
    assert_eq!(
        t.editor_e
            .request("GET", &chunk_path(&t.p1, &so, &co), None)
            .status,
        200
    );
    assert!(
        t.lab.count("SELECT count(*) FROM audit WHERE action IN ('search', 'status', 'get_chunk') AND result = 'denied'") >= 3,
        "B's refused reads are audited"
    );
}

// ------------------------------------------------------------------ L04 ----

fn listed<'a>(library: &'a Value, path: &str) -> Option<&'a Value> {
    library["documents"]
        .as_array()
        .expect("documents")
        .iter()
        .find(|row| row["path"] == path)
}

fn paths(library: &Value) -> Vec<String> {
    library["documents"]
        .as_array()
        .expect("documents")
        .iter()
        .map(|row| text(&row["path"]))
        .collect()
}

/// L04-T01: the library names only what each caller may open, with the
/// actions the server would allow; readers never learn that drafts or
/// restricted documents exist, outsiders get the same not found as an
/// unknown project, and a change of role or membership shows on the next
/// call. The ETag lets a polling tab ask "anything new?" for 304.
#[test]
fn l04_the_library_lists_only_what_each_caller_may_open() {
    let t = team();
    let (doc, r1) = publish_at(&t.editor_a, &t.p1, PATH, P1_TEXT, false);
    let only = create(
        &t.editor_a,
        &t.p1,
        json!({ "path": "drafts/only.md", "content": "# Nháp\n\nDRAFT404 chưa công bố.\n" }),
    );
    assert_eq!(only.status, 201, "{}", only.body);
    let only_draft = text(&only.json()["draft"]["id"]);
    let (secret, _) = publish_at(
        &t.admin1,
        &t.p1,
        "secret/plan.md",
        "# Kế hoạch mật\n\nSIGMA555 chỉ nhóm đặc biệt được xem.\n",
        true,
    );
    publish_at(&t.editor_a, &t.p2, "p2/other.md", P2_TEXT, false);

    // Reader B: the published, unrestricted document only, read-only.
    let reply = t.reader_b.request("GET", &documents(&t.p1), None);
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    let b = reply.json();
    assert_eq!(b["role"], "reader");
    assert_eq!(b["can_create"], false);
    assert_eq!(paths(&b), vec![PATH.to_owned()]);
    let row = listed(&b, PATH).expect("payment");
    assert_eq!(row["id"], doc.as_str());
    assert_eq!(row["head"]["revision_id"], r1.as_str());
    assert_eq!(row["head_author_name"], "editora");
    assert_eq!(row["state"], "active");
    assert_eq!(row["can_write"], false);
    assert_eq!(row["can_withdraw"], false);
    assert!(row["my_draft"].is_null());
    for mark in [
        "drafts/only.md",
        "DRAFT404",
        "secret",
        "SIGMA555",
        "p2/other.md",
        "24 giờ",
    ] {
        assert!(!reply.body.contains(mark), "reader list leaks {mark}");
    }

    // Editor E: may write the unpublished document (no head) but its draft
    // is A's, so it is not E's draft; the restricted one stays hidden.
    let e = t.editor_e.request("GET", &documents(&t.p1), None).json();
    assert_eq!(e["role"], "editor");
    assert_eq!(e["can_create"], true);
    assert_eq!(paths(&e), vec!["business/payment.md", "drafts/only.md"]);
    let unpublished = listed(&e, "drafts/only.md").expect("only");
    assert!(unpublished["head"].is_null());
    assert_eq!(unpublished["can_write"], true);
    assert!(unpublished["my_draft"].is_null(), "{unpublished}");
    assert_eq!(listed(&e, PATH).expect("payment")["can_withdraw"], false);

    // Editor A sees the own draft, still open, no job yet.
    let a = t.editor_a.request("GET", &documents(&t.p1), None).json();
    let mine = &listed(&a, "drafts/only.md").expect("only")["my_draft"];
    assert_eq!(mine["draft"]["id"], only_draft.as_str());
    assert_eq!(mine["draft"]["state"], "open");
    assert!(mine["job"].is_null());
    assert!(listed(&a, "secret/plan.md").is_none());

    // Admin: everything, withdraw allowed; P2 never shows in P1.
    let admin = t.admin1.request("GET", &documents(&t.p1), None).json();
    assert_eq!(admin["role"], "project_admin");
    assert_eq!(
        paths(&admin),
        vec!["business/payment.md", "drafts/only.md", "secret/plan.md"]
    );
    let row = listed(&admin, "secret/plan.md").expect("secret");
    assert_eq!(row["id"], secret.as_str());
    assert_eq!(row["restricted"], true);
    assert_eq!(row["can_withdraw"], true);

    // Outsider C and an unknown project: the same not found, no trace.
    let unknown = t.reader_c.request(
        "GET",
        &documents("00000000-0000-4000-8000-000000000000"),
        None,
    );
    assert_not_found(&unknown, "unknown project");
    let outsider = t.reader_c.request("GET", &documents(&t.p1), None);
    assert_not_found(&outsider, "outsider");
    assert_eq!(outsider.json()["error"], unknown.json()["error"]);
    assert!(!outsider.body.contains(PATH));
    assert!(outsider.header("etag").is_none());

    // Polling: 304 while nothing B may see changed. A's saved draft is not
    // B's business; A's publication is.
    let etag = t
        .reader_b
        .request("GET", &documents(&t.p1), None)
        .header("etag")
        .expect("etag")
        .to_owned();
    let same = t
        .reader_b
        .request_with("GET", &documents(&t.p1), &[("If-None-Match", &etag)], None);
    assert_eq!(same.status, 304, "{}", same.body);
    assert!(same.body.is_empty());
    assert_eq!(same.header("etag"), Some(etag.as_str()));
    let branch = t
        .editor_a
        .request("POST", &new_draft(&t.p1, &doc), Some("{}"));
    assert_eq!(branch.status, 201, "{}", branch.body);
    let v2 = text(&branch.json()["draft"]["id"]);
    let saved = save(
        &t.editor_a,
        &t.p1,
        &v2,
        branch.header("etag"),
        &P1_TEXT.replace("24 giờ", "48 giờ"),
    );
    assert_eq!(saved.status, 200, "{}", saved.body);
    let still =
        t.reader_b
            .request_with("GET", &documents(&t.p1), &[("If-None-Match", &etag)], None);
    assert_eq!(still.status, 304, "a saved draft changes nothing for B");
    let a_mine = t.editor_a.request("GET", &documents(&t.p1), None).json();
    assert_eq!(
        listed(&a_mine, PATH).expect("payment")["my_draft"]["draft"]["id"],
        v2.as_str()
    );
    let r2 = publish(&t.editor_a, &t.p1, &doc, &v2);
    let changed =
        t.reader_b
            .request_with("GET", &documents(&t.p1), &[("If-None-Match", &etag)], None);
    assert_eq!(changed.status, 200, "{}", changed.body);
    assert_ne!(changed.header("etag"), Some(etag.as_str()));
    assert_eq!(
        listed(&changed.json(), PATH).expect("payment")["head"]["revision_id"],
        r2.as_str()
    );
    let a_after = t.editor_a.request("GET", &documents(&t.p1), None).json();
    assert!(
        listed(&a_after, PATH).expect("payment")["my_draft"].is_null(),
        "a published draft is no longer pending"
    );

    // Roles are read again on every call.
    let b_id = user_id(&t.reader_b);
    let member = format!("/api/v1/projects/{}/members/{b_id}", t.p1);
    let promoted = t.admin1.request(
        "PUT",
        &member,
        Some(&json!({ "role": "editor" }).to_string()),
    );
    assert_eq!(promoted.status, 200, "{}", promoted.body);
    let b2 = t.reader_b.request("GET", &documents(&t.p1), None).json();
    assert_eq!(b2["role"], "editor");
    assert_eq!(b2["can_create"], true);
    assert_eq!(listed(&b2, PATH).expect("payment")["can_write"], true);

    // Withdrawn: gone for everyone but admins, who see it without actions.
    withdraw_over_rest(&t.admin1, &t.p1, &doc);
    let b3 = t.reader_b.request("GET", &documents(&t.p1), None).json();
    assert!(listed(&b3, PATH).is_none(), "{b3}");
    let admin3 = t.admin1.request("GET", &documents(&t.p1), None).json();
    let gone = listed(&admin3, PATH).expect("admin sees withdrawn");
    assert_eq!(gone["state"], "withdrawn");
    assert_eq!(gone["can_write"], false);
    assert_eq!(gone["can_withdraw"], false);

    // Removal stops the next call with the same session, and is audited.
    let removed = t.admin1.request("DELETE", &member, None);
    assert_eq!(removed.status, 204, "{}", removed.body);
    assert_not_found(
        &t.reader_b
            .request_with("GET", &documents(&t.p1), &[("If-None-Match", &etag)], None),
        "after removal",
    );
    assert!(
        t.lab.count(
            "SELECT count(*) FROM audit WHERE action = 'document.list' AND result = 'denied'"
        ) >= 2,
        "refused lists are audited"
    );
}
