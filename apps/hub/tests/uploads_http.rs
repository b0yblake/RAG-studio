//! L11 over real HTTP on loopback: drafts sent from a folder with their own
//! kind of credential. An AI client's credential cannot upload and the
//! uploader's cannot read; only an editor can pair one, and only while they
//! are one; nothing the uploader sends is published, overwrites a newer
//! version or somebody's draft, or brings a withdrawn document back.
//! Lab accounts and fixture text only.

mod common;

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use common::{Browser, Reply};
use rag_documents::sha256_hex;
use rag_hub::runtime::NetProfile;
use rag_hub::{Hub, HubConfig, RunningHub};
use rag_store::StoreError;
use serde_json::{Value, json};

const PASSWORD: &str = "lab only passphrase 0001";
const V1: &str = "# Đối soát\n\n## Nội bộ\nALPHA731 được xử lý sau 24 giờ.\n";
const V2: &str = "# Đối soát\n\n## Nội bộ\nALPHA731 được xử lý sau 48 giờ.\n";
const V3: &str = "# Đối soát\n\n## Nội bộ\nALPHA731 được xử lý sau 72 giờ.\n";
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

struct Lab {
    _dir: tempfile::TempDir,
    rt: tokio::runtime::Runtime,
    hub: Option<RunningHub>,
    addr: SocketAddr,
    admin: Browser<'static>,
    editor: Browser<'static>,
    reader: Browser<'static>,
    editor_id: String,
    project: String,
    other: String,
}

impl Drop for Lab {
    fn drop(&mut self) {
        if let Some(hub) = self.hub.take() {
            let _ = self.rt.block_on(hub.shutdown());
        }
    }
}

fn signed_in(addr: SocketAddr, login: &str) -> Browser<'static> {
    let mut browser = Browser::dev(addr);
    let reply = browser.login(login, PASSWORD);
    assert_eq!(reply.status, 200, "login {login}: {}", reply.body);
    browser
}

fn post(who: &Browser<'_>, path: &str, body: &Value, status: u16) -> Value {
    let reply = who.request("POST", path, Some(&body.to_string()));
    assert_eq!(reply.status, status, "{path}: {}", reply.body);
    reply.json()
}

fn text(value: &Value) -> String {
    value.as_str().expect("text").to_owned()
}

impl Lab {
    /// Two projects of one admin; the editor and the reader are in both.
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = common::data_root(dir.path());
        rag_hub::admin::create_operator(&root, "operator", "Operator", PASSWORD).expect("operator");
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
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
        assert_eq!(common::wait_until_settled(addr).0, 200);
        let op = signed_in(addr, "operator");
        let user = |login: &str| {
            let body = json!({ "login": login, "display_name": login, "password": PASSWORD });
            text(&post(&op, "/api/v1/users", &body, 201)["user"]["id"])
        };
        let (admin_id, editor_id, _) = (user("admin1"), user("editora"), user("readerb"));
        let project = |name: &str| {
            let body = json!({ "name": name, "admin_user_id": admin_id });
            text(&post(&op, "/api/v1/projects", &body, 201)["project"]["id"])
        };
        let (project, other) = (project("Payments"), project("Other"));
        let admin = signed_in(addr, "admin1");
        for project in [&project, &other] {
            for (login, role) in [("editora", "editor"), ("readerb", "reader")] {
                let path = format!("/api/v1/projects/{project}/members");
                post(&admin, &path, &json!({ "login": login, "role": role }), 201);
            }
        }
        Self {
            _dir: dir,
            rt,
            hub: Some(hub),
            addr,
            admin,
            editor: signed_in(addr, "editora"),
            reader: signed_in(addr, "readerb"),
            editor_id,
            project,
            other,
        }
    }

    fn one(&self, sql: &str) -> String {
        let store = self.hub.as_ref().expect("hub").state().store();
        store
            .expect("store")
            .read(|conn| {
                conn.query_row(sql, [], |row| row.get::<_, Option<String>>(0))
                    .map_err(StoreError::from)
            })
            .expect("query")
            .unwrap_or_default()
    }

    fn path(&self, rest: &str) -> String {
        format!("/api/v1/projects/{}/{rest}", self.project)
    }

    /// A pairing code, or the refusal.
    fn code(&self, who: &Browser<'_>, purpose: Option<&str>, channel: &str) -> Reply {
        let mut body = json!({
            "project_id": self.project, "channel": channel, "device_label": "Laptop A",
        });
        if let Some(purpose) = purpose {
            body["purpose"] = json!(purpose);
        }
        who.request("POST", "/api/v1/pairings", Some(&body.to_string()))
    }

    fn claim(&self, code: &str, purpose: Option<&str>, secret: &str) -> Reply {
        let mut body = json!({
            "code": code, "project_id": self.project, "device_name": "A-PC",
            "claim_challenge": sha256_hex(secret.as_bytes()),
        });
        if let Some(purpose) = purpose {
            body["purpose"] = json!(purpose);
        }
        self.plain("/api/v1/pairings/claim", &body)
    }

    /// What a program without a session sends.
    fn plain(&self, path: &str, body: &Value) -> Reply {
        let host = self.addr.to_string();
        let body = body.to_string();
        common::send(self.addr, None, &host, "POST", path, &[], Some(&body)).expect("send")
    }

    fn device(&self, token: &str, method: &str, path: &str, body: Option<&Value>) -> Reply {
        let host = self.addr.to_string();
        let bearer = format!("Bearer {token}");
        let body = body.map(Value::to_string);
        common::send(
            self.addr,
            None,
            &host,
            method,
            path,
            &[("Authorization", &bearer)],
            body.as_deref(),
        )
        .expect("send")
    }

    /// Pairs a device of `who` for `purpose`; its credential as the Hub
    /// sent it.
    fn pair(&self, who: &Browser<'_>, purpose: &str) -> Value {
        let issued = self.code(who, Some(purpose), "internal");
        assert_eq!(issued.status, 201, "{}", issued.body);
        let issued = issued.json()["pairing"].clone();
        let secret = format!(
            "{:032x}{:032x}",
            uuid::Uuid::new_v4().as_u128(),
            uuid::Uuid::new_v4().as_u128()
        );
        let claimed = self.claim(&text(&issued["code"]), Some(purpose), &secret);
        assert_eq!(claimed.status, 200, "{}", claimed.body);
        assert_eq!(claimed.json()["pairing"]["purpose"], purpose);
        let id = text(&issued["id"]);
        let confirmed = post(
            who,
            &format!("/api/v1/pairings/{id}/confirm"),
            &json!({ "project_id": self.project }),
            201,
        );
        assert_eq!(confirmed["binding"]["purpose"], purpose);
        let redeemed = self.plain(
            &format!("/api/v1/pairings/{id}/redeem"),
            &json!({ "claim_secret": secret }),
        );
        assert_eq!(redeemed.status, 200, "{}", redeemed.body);
        redeemed.json()
    }

    fn put(&self, token: &str, body: &Value) -> Reply {
        self.device(token, "POST", &self.path("sync/drafts"), Some(body))
    }

    fn compare(&self, token: &str, path: &str) -> Value {
        let reply = self.device(
            token,
            "POST",
            &self.path("sync/compare"),
            Some(&json!({ "paths": [path] })),
        );
        assert_eq!(reply.status, 200, "{}", reply.body);
        reply.json()["files"][0].clone()
    }

    fn publish(&self, who: &Browser<'_>, doc: &str, draft: &str) {
        let meta = who.request("GET", &self.path(&format!("documents/{doc}")), None);
        let etag = meta.header("etag").expect("etag").to_owned();
        let base = meta.json()["document"]["head"]["revision_id"].clone();
        let key = format!("test-{}", uuid::Uuid::new_v4());
        let reply = who.request_with(
            "POST",
            &self.path(&format!("documents/{doc}/publish")),
            &[("If-Match", &etag), ("Idempotency-Key", &key)],
            Some(&json!({ "draft_id": draft, "base_revision_id": base }).to_string()),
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
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn file(path: &str, content: &str) -> Value {
    json!({ "path": path, "content": content, "sha256": sha256_hex(content.as_bytes()) })
}

fn with(mut body: Value, extra: Value) -> Value {
    for (key, value) in extra.as_object().expect("object") {
        body[key] = value.clone();
    }
    body
}

const DOC: &str = "business/payment.md";

#[test]
fn only_an_editor_pairs_an_uploader_and_the_two_credentials_never_mix() {
    let lab = Lab::new();
    // A reader may pair an AI client, never an uploader.
    assert_eq!(lab.code(&lab.reader, None, "internal").status, 201);
    let refused = lab.code(&lab.reader, Some("sync"), "internal");
    assert_eq!(refused.status, 403, "{}", refused.body);
    // Uploading is not a cloud matter, and there is no third purpose.
    let cloud = lab.code(&lab.editor, Some("sync"), "claude_cloud");
    assert_eq!((cloud.status, &*cloud.code()), (400, "invalid_channel"));
    assert_eq!(lab.code(&lab.editor, Some("admin"), "internal").status, 400);

    // The program says what it is for. A code for something else is dead
    // afterwards, whichever way round, also for a program that says nothing
    // (older than L11: it reads).
    for (made, claimed) in [
        ("read", Some("sync")),
        ("sync", Some("read")),
        ("sync", None),
    ] {
        let issued = lab.code(&lab.editor, Some(made), "internal");
        assert_eq!(issued.status, 201, "{}", issued.body);
        let code = text(&issued.json()["pairing"]["code"]);
        let refused = lab.claim(&code, claimed, "s");
        assert_eq!(
            (refused.status, &*refused.code()),
            (409, "purpose_mismatch")
        );
        assert_eq!(lab.claim(&code, Some(made), "s").code(), "invalid_code");
    }

    let uploader = lab.pair(&lab.editor, "sync");
    let ai = lab.pair(&lab.editor, "read");
    assert_eq!(
        (&uploader["purpose"], &ai["purpose"]),
        (&json!("sync"), &json!("read"))
    );
    let (up, read) = (text(&uploader["access_token"]), text(&ai["access_token"]));
    assert!(up.starts_with("rgu_a_") && read.starts_with("rgd_a_"));
    assert!(text(&uploader["refresh_token"]).starts_with("rgu_r_"));

    // The AI client's credential sends nothing and learns nothing here.
    for (path, body) in [
        ("sync/drafts", file(DOC, V1)),
        ("sync/compare", json!({ "paths": [DOC] })),
    ] {
        let refused = lab.device(&read, "POST", &lab.path(path), Some(&body));
        assert_eq!(
            (refused.status, &*refused.code()),
            (403, "wrong_credential_purpose"),
            "{path}"
        );
        // Neither does a person's session, nor nobody.
        let session = lab
            .editor
            .request("POST", &lab.path(path), Some(&body.to_string()));
        assert_eq!(session.code(), "device_credential_required");
        assert_eq!(lab.plain(&lab.path(path), &body).status, 401);
    }
    // The uploader reads nothing: not the index, not a document.
    for (method, path, body) in [
        ("GET", "status", None),
        ("POST", "search", Some(json!({ "query": "ALPHA731" }))),
        ("GET", "snapshots/s/chunks/c", None),
    ] {
        let refused = lab.device(&up, method, &lab.path(path), body.as_ref());
        assert_eq!(
            (refused.status, &*refused.code()),
            (403, "wrong_credential_purpose"),
            "{path}"
        );
    }
    for (method, path) in [
        ("GET", "documents"),
        ("POST", "documents"),
        ("GET", "members"),
    ] {
        let refused = lab.device(&up, method, &lab.path(path), None);
        assert_eq!(refused.code(), "session_required", "{path}");
    }
    // Another project of the same person is not there.
    let elsewhere = format!("/api/v1/projects/{}/sync/drafts", lab.other);
    let refused = lab.device(&up, "POST", &elsewhere, Some(&file(DOC, V1)));
    assert_eq!(refused.status, 404);
    assert_eq!(lab.one("SELECT count(*) || '' FROM documents"), "0");
}

#[test]
fn an_upload_is_a_draft_and_never_overwrites_what_others_did() {
    let lab = Lab::new();
    let up = text(&lab.pair(&lab.editor, "sync")["access_token"]);
    assert_eq!(lab.compare(&up, DOC)["standing"], "free");

    // New: a draft of the editor, invisible to the reader, with its commit.
    let first = with(
        file(DOC, V1),
        json!({ "git": { "commit": COMMIT, "modified": true } }),
    );
    let made = lab.put(&up, &first);
    assert_eq!(made.status, 200, "{}", made.body);
    let made = made.json();
    let doc = text(&made["document_id"]);
    assert_eq!(
        made["draft"]["git"],
        json!({ "commit": COMMIT, "modified": true })
    );
    let library = |who: &Browser<'_>| who.request("GET", &lab.path("documents"), None).json();
    assert_eq!(library(&lab.reader)["documents"], json!([]));
    assert_eq!(
        library(&lab.editor)["documents"][0]["my_draft"]["draft"]["source"],
        "sync"
    );
    assert_eq!(
        lab.one("SELECT count(*) || '' FROM revisions"),
        "0",
        "never published"
    );

    // The same request again, as after a lost reply: the same draft.
    let again = lab.put(&up, &first).json();
    assert_eq!(again["draft"]["id"], made["draft"]["id"]);
    // Another text for the same new path is somebody's work, not free.
    assert_eq!(lab.put(&up, &file(DOC, V2)).code(), "path_exists");
    assert_eq!(lab.one("SELECT count(*) || '' FROM drafts"), "1");

    // A person publishes it on the Web; the revision keeps the mark.
    lab.publish(&lab.editor, &doc, &text(&made["draft"]["id"]));
    assert_eq!(
        lab.one("SELECT source || git_commit || git_modified FROM revisions"),
        format!("sync{COMMIT}1")
    );
    let standing = lab.compare(&up, DOC);
    let head = text(&standing["head"]["revision_id"]);
    assert_eq!(standing["head"]["sha256"], json!(sha256_hex(V1.as_bytes())));
    assert_eq!(standing.get("draft"), None);

    // A change is a new draft on that head, then saves into it.
    let on_head = json!({ "document_id": doc, "base_revision_id": head });
    let second = lab.put(&up, &with(file(DOC, V2), on_head.clone())).json();
    assert_eq!(second["draft"]["base_revision_id"], json!(head));
    let save = |draft: &Value, content: &str| {
        with(
            file(DOC, content),
            json!({ "document_id": doc, "draft": { "id": draft["id"], "etag": draft["etag"] } }),
        )
    };
    let third = lab.put(&up, &save(&second["draft"], V3)).json();
    assert_eq!(third["draft"]["id"], second["draft"]["id"]);
    // The reply to that save was lost: sent again, it is the same draft.
    let replayed = lab.put(&up, &save(&second["draft"], V3)).json();
    assert_eq!(replayed["draft"]["etag"], third["draft"]["etag"]);

    // The editor changes the draft on the Web: the uploader stops there.
    let draft_path = lab.path(&format!("drafts/{}", text(&third["draft"]["id"])));
    let edited = lab.editor.request_with(
        "PUT",
        &draft_path,
        &[(
            "If-Match",
            &format!("\"{}\"", text(&third["draft"]["etag"])),
        )],
        Some(&json!({ "content": "# Sửa trên Web\n" }).to_string()),
    );
    assert_eq!(edited.status, 200, "{}", edited.body);
    assert_eq!(
        edited.json()["draft"]["source"],
        "web",
        "no longer that commit"
    );
    let refused = lab.put(&up, &save(&third["draft"], V2));
    assert_eq!((refused.status, &*refused.code()), (412, "etag_mismatch"));
    assert_eq!(
        lab.editor.request("GET", &draft_path, None).json()["content"],
        "# Sửa trên Web\n"
    );

    // Someone else publishes first: neither a save nor a new draft on the
    // old head goes through.
    let theirs = lab.admin.request(
        "POST",
        &lab.path(&format!("documents/{doc}/drafts")),
        Some(&json!({ "content": V2 }).to_string()),
    );
    assert_eq!(theirs.status, 201, "{}", theirs.body);
    lab.publish(&lab.admin, &doc, &text(&theirs.json()["draft"]["id"]));
    for body in [
        save(&edited.json()["draft"], V3),
        with(file(DOC, V3), on_head),
    ] {
        let refused = lab.put(&up, &body);
        assert_eq!((refused.status, &*refused.code()), (409, "base_changed"));
    }

    // Withdrawn is final.
    let meta = lab
        .admin
        .request("GET", &lab.path(&format!("documents/{doc}")), None);
    let withdrawn = lab.admin.request_with(
        "POST",
        &lab.path(&format!("documents/{doc}/withdraw")),
        &[("If-Match", meta.header("etag").expect("etag"))],
        Some(&json!({ "reason": "Hết hiệu lực" }).to_string()),
    );
    assert_eq!(withdrawn.status, 200, "{}", withdrawn.body);
    assert_eq!(lab.compare(&up, DOC)["standing"], "withdrawn");
    assert_eq!(lab.put(&up, &file(DOC, V3)).code(), "path_exists");
    let refused = lab.put(&up, &with(file(DOC, V3), json!({ "document_id": doc })));
    assert_eq!(refused.code(), "document_withdrawn");
}

#[test]
fn a_changed_uploader_is_stopped_by_the_hub_too() {
    let lab = Lab::new();
    let up = text(&lab.pair(&lab.editor, "sync")["access_token"]);
    let secret = format!("# Khóa\ntoken = ghp_{}\n", "aB3".repeat(12));
    for (body, status, code) in [
        (file("a.md", &secret), 422, "secret_detected"),
        (file("a.html", "<p>x</p>"), 415, "unsupported_file_type"),
        (file("../a.md", V1), 400, "path_outside_project"),
        (file("a.md", "<script>x</script>"), 422, "executable_html"),
        (
            file("a.md", &"x".repeat(512 * 1024 + 1)),
            413,
            "document_too_large",
        ),
        (
            json!({ "path": "a.md", "content": V1, "sha256": "0".repeat(64) }),
            400,
            "sha256_mismatch",
        ),
        (
            with(file("a.md", V1), json!({ "git": { "commit": "main" } })),
            400,
            "invalid_git_commit",
        ),
        (
            with(file("a.md", V1), json!({ "publish": true })),
            400,
            "invalid_request",
        ),
    ] {
        let refused = lab.put(&up, &body);
        assert_eq!((refused.status, &*refused.code()), (status, code));
    }
    assert_eq!(lab.one("SELECT count(*) || '' FROM blobs"), "0");
    // Code is text: JSX passes where the Web would see active HTML.
    let jsx = "export const F = () => <form onSubmit={go}><style>{css}</style></form>;\n";
    assert_eq!(lab.put(&up, &file("code/app/F.tsx", jsx)).status, 200);
    let web = json!({ "path": "code/app/G.tsx", "content": jsx }).to_string();
    let refused = lab
        .editor
        .request("POST", &lab.path("documents"), Some(&web));
    assert_eq!(
        refused.code(),
        "unsupported_file_type",
        "code enters from a folder only"
    );

    // An uploader of another editor does not touch this one's draft, even
    // when it is an admin's, who may open it.
    let mine = lab.put(&up, &file(DOC, V1)).json();
    let admins = text(&lab.pair(&lab.admin, "sync")["access_token"]);
    assert_eq!(lab.compare(&admins, DOC).get("draft"), None);
    let body = with(
        file(DOC, V2),
        json!({
            "document_id": mine["document_id"],
            "draft": { "id": mine["draft"]["id"], "etag": mine["draft"]["etag"] },
        }),
    );
    assert_eq!(lab.put(&admins, &body).status, 404);

    // The audit names the device and holds no text.
    assert_ne!(
        lab.one("SELECT count(*) || '' FROM audit WHERE action = 'sync.upload' AND actor_kind = 'device' AND result = 'ok' AND device_id IS NOT NULL"),
        "0"
    );
}

#[test]
fn losing_the_role_or_the_binding_stops_the_next_upload() {
    let lab = Lab::new();
    let up = text(&lab.pair(&lab.editor, "sync")["access_token"]);
    assert_eq!(lab.put(&up, &file(DOC, V1)).status, 200);
    let role = |role: &str| {
        let path = lab.path(&format!("members/{}", lab.editor_id));
        let reply = lab
            .admin
            .request("PUT", &path, Some(&json!({ "role": role }).to_string()));
        assert_eq!(reply.status, 200, "{}", reply.body);
    };
    role("reader");
    let paths = json!({ "paths": [DOC] });
    assert_eq!(lab.put(&up, &file("b.md", V1)).status, 403);
    assert_eq!(
        lab.device(&up, "POST", &lab.path("sync/compare"), Some(&paths))
            .status,
        403
    );
    role("editor");
    assert_eq!(lab.put(&up, &file("b.md", V1)).status, 200);

    // Revoked on the Web, by the person: the very next request fails.
    let bindings = lab.editor.request("GET", "/api/v1/bindings", None).json();
    let binding = &bindings["bindings"][0];
    assert_eq!(binding["purpose"], "sync");
    let path = format!("/api/v1/bindings/{}/revoke", text(&binding["id"]));
    post(&lab.editor, &path, &json!({}), 200);
    let refused = lab.put(&up, &file("c.md", V1));
    assert_eq!(
        (refused.status, &*refused.code()),
        (401, "credential_revoked")
    );
    assert_eq!(lab.one("SELECT count(*) || '' FROM documents"), "2");
}

const COMMIT_2: &str = "89abcdef0123456789abcdef0123456789abcdef";
const PAY: &str = "src/pay.ts";
const REFUND: &str = "src/refund.ts";
const PAY_1: &str = "\
import { db } from './db';

export class PaymentService {
  /** Closes the daily batch. */
  close(day: string) {
    return db.closePayments(day);
  }
}
";
const REFUND_1: &str = "\
export class RefundService {
  /** Closes the daily batch. */
  close(day: string) {
    return queue.drain(day);
  }
}
";

/// K02 on source code: two methods of one name in two files are two
/// answers, each with its own file, class, lines and commit, and what an AI
/// opens is the version that was published, whatever was sent since.
#[test]
fn a_symbol_is_found_in_its_file_at_the_commit_that_was_published() {
    let lab = Lab::new();
    let up = text(&lab.pair(&lab.editor, "sync")["access_token"]);
    let ai = text(&lab.pair(&lab.reader, "read")["access_token"]);
    let git =
        |commit: &str, modified: bool| json!({ "git": { "commit": commit, "modified": modified } });
    let send = |body: Value| {
        let reply = lab.put(&up, &body);
        assert_eq!(reply.status, 200, "{}", reply.body);
        reply.json()
    };
    let publish = |sent: &Value| {
        lab.publish(
            &lab.editor,
            &text(&sent["document_id"]),
            &text(&sent["draft"]["id"]),
        );
    };
    let pay = send(with(file(PAY, PAY_1), git(COMMIT, false)));
    let refund = send(with(file(REFUND, REFUND_1), git(COMMIT, true)));
    let search = |query: &str| {
        let reply = lab.device(
            &ai,
            "POST",
            &lab.path("search"),
            Some(&json!({ "query": query })),
        );
        assert_eq!(reply.status, 200, "{}", reply.body);
        reply.json()
    };
    assert_eq!(
        search("close")["status"],
        "no_match",
        "drafts are not found"
    );
    publish(&pay);
    publish(&refund);

    let found = search("close");
    let mut seen: Vec<_> = found["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .filter(|hit| hit["heading"] == "close")
        .map(|hit| {
            (
                text(&hit["path"]),
                text(&hit["section_path"]),
                hit["locator"]["line_start"].as_u64().expect("line"),
                hit["locator"]["line_end"].as_u64().expect("line"),
                hit["git"].clone(),
            )
        })
        .collect();
    seen.sort_by(|a, b| a.0.cmp(&b.0));
    let mark = |modified: bool| json!({ "commit": COMMIT, "modified": modified });
    assert_eq!(
        seen,
        [
            (
                PAY.to_owned(),
                "PaymentService > close".to_owned(),
                4,
                7,
                mark(false)
            ),
            (
                REFUND.to_owned(),
                "RefundService > close".to_owned(),
                2,
                5,
                mark(true)
            ),
        ]
    );
    // Named in full, the right one comes first.
    let named = search("RefundService.close");
    assert_eq!(named["hits"][0]["path"], REFUND);

    let open = |found: &Value, path: &str| {
        let hits = found["hits"].as_array().expect("hits");
        let hit = hits
            .iter()
            .find(|hit| hit["path"] == path && hit["heading"] == "close")
            .expect("hit");
        let at = format!(
            "snapshots/{}/chunks/{}",
            text(&found["snapshot"]),
            text(&hit["chunk_id"])
        );
        lab.device(&ai, "GET", &lab.path(&at), None)
    };
    let opened = open(&found, REFUND);
    assert_eq!(opened.status, 200, "{}", opened.body);
    let opened = opened.json();
    assert!(text(&opened["text"]).contains("queue.drain(day)"));
    assert!(!text(&opened["text"]).contains("closePayments"));
    assert_eq!(
        (&opened["path"], &opened["git"]),
        (&json!(REFUND), &mark(true))
    );
    let status = lab.device(&ai, "GET", &lab.path("status"), None).json();
    assert_eq!(status["code_chunker"], "code-symbols-v1");

    // Another version is sent, from another commit: until a person publishes
    // it, the AI keeps getting the text and the commit that were published.
    let next = format!("// moved down\n\n{REFUND_1}").replace("queue.drain", "queue.flush");
    let head = lab.compare(&up, REFUND)["head"].clone();
    let sent = send(with(
        with(file(REFUND, &next), git(COMMIT_2, false)),
        json!({ "document_id": refund["document_id"], "base_revision_id": head["revision_id"] }),
    ));
    let opened = open(&search("close"), REFUND).json();
    assert!(text(&opened["text"]).contains("queue.drain"));
    assert_eq!(opened["git"]["commit"], COMMIT);
    publish(&sent);
    let opened = open(&search("close"), REFUND).json();
    assert!(text(&opened["text"]).contains("queue.flush"));
    assert_eq!(opened["git"]["commit"], COMMIT_2);
    assert_eq!(opened["locator"], json!({ "line_start": 4, "line_end": 7 }));
}

/// Rights are read again at every call: code that was uploaded, published
/// and already found is not served to somebody who lost the project.
#[test]
fn losing_access_after_the_upload_blocks_the_next_read() {
    let lab = Lab::new();
    let up = text(&lab.pair(&lab.editor, "sync")["access_token"]);
    let ai = text(&lab.pair(&lab.reader, "read")["access_token"]);
    let sent = lab.put(&up, &file(PAY, PAY_1)).json();
    lab.publish(
        &lab.editor,
        &text(&sent["document_id"]),
        &text(&sent["draft"]["id"]),
    );
    let query = json!({ "query": "closePayments" });
    let find = || lab.device(&ai, "POST", &lab.path("search"), Some(&query));
    let found = find().json();
    let at = lab.path(&format!(
        "snapshots/{}/chunks/{}",
        text(&found["snapshot"]),
        text(&found["hits"][0]["chunk_id"])
    ));
    assert_eq!(lab.device(&ai, "GET", &at, None).status, 200);

    let reader = text(&lab.reader.request("GET", "/api/v1/me", None).json()["user"]["id"]);
    let member = lab.path(&format!("members/{reader}"));
    let removed = lab.admin.request("DELETE", &member, None);
    assert!((200..300).contains(&removed.status), "{}", removed.body);
    for reply in [lab.device(&ai, "GET", &at, None), find()] {
        assert!(matches!(reply.status, 401 | 403 | 404), "{}", reply.status);
        assert!(!reply.body.contains("closePayments") && !reply.body.contains(PAY));
    }
}
