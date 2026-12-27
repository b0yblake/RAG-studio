//! What the Hub does when something under it fails (L14-T03): no room on
//! the disk, a database that takes no writes, a database that is damaged,
//! a log nobody reads. Nothing is served that the rights do not allow,
//! nothing is said to be saved that is not, and no job stays stuck.

mod common;
#[path = "common/process.rs"]
mod hub_process;
#[path = "common/people.rs"]
mod people;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::Stdio;
use std::time::Duration;

use common::{Browser, Reply};
use hub_process::{LAB_PASSWORD, spawn_hub_with};
use people::{
    Asks, Device, device, docs, new_document, pair, publish, signed_in, string, wait_job, wanted,
};
use rag_hub::runtime::{NetProfile, RunningHub};
use rag_hub::{Hub, HubConfig};
use rag_store::StoreError;
use serde_json::json;

const RULE: &str = "# Giữ hàng\n\n## Thời hạn\nHOLD42: giữ hàng trong 24 giờ.\n";
const T0: &str = "2026-06-01T00:00:00Z";
const LATER: &str = "2026-06-01T01:00:01Z";

struct Lab {
    _dir: tempfile::TempDir,
    root: rag_core::data_root::DataRoot,
    rt: tokio::runtime::Runtime,
    hub: Option<RunningHub>,
}

impl Drop for Lab {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Lab {
    /// One project of `admin1`; `editora` writes, `readerb` reads,
    /// `outsider` is no member. The rule is published.
    fn new() -> (Self, Case) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = common::data_root(dir.path());
        rag_hub::admin::create_operator(&root, "operator", "Operator", LAB_PASSWORD)
            .expect("operator");
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("runtime");
        let mut lab = Self {
            _dir: dir,
            root,
            rt,
            hub: None,
        };
        lab.start();
        let op = lab.signed_in("operator");
        let mut ids = std::collections::HashMap::new();
        for login in ["admin1", "editora", "readerb", "outsider"] {
            let body = json!({ "login": login, "display_name": login, "password": LAB_PASSWORD });
            let made = wanted(
                op.request("POST", "/api/v1/users", Some(&body.to_string())),
                201,
            );
            ids.insert(login, string(&made["user"]["id"]));
        }
        let body = json!({ "name": "Payments", "admin_user_id": ids["admin1"] }).to_string();
        let project = string(
            &wanted(op.request("POST", "/api/v1/projects", Some(&body)), 201)["project"]["id"],
        );
        let admin = lab.signed_in("admin1");
        for (login, role) in [("editora", "editor"), ("readerb", "reader")] {
            let body = json!({ "login": login, "role": role }).to_string();
            wanted(
                admin.request(
                    "POST",
                    &format!("/api/v1/projects/{project}/members"),
                    Some(&body),
                ),
                201,
            );
        }
        let rule = publish(&admin, &project, "rules/hold.md", RULE, false);
        let reader = ids.remove("readerb").expect("reader");
        (
            lab,
            Case {
                project,
                rule,
                reader,
            },
        )
    }

    fn start(&mut self) {
        let config = HubConfig {
            data_root: self.root.clone(),
            bind: "127.0.0.1:0".parse().expect("bind"),
            web_dir: None,
            net: NetProfile::Dev,
        };
        let hub = self.rt.block_on(Hub::start(config)).expect("hub");
        common::wait_until_settled(hub.local_addr());
        self.hub = Some(hub);
    }

    fn stop(&mut self) {
        if let Some(hub) = self.hub.take() {
            let _ = self.rt.block_on(hub.shutdown());
        }
    }

    fn hub(&self) -> &RunningHub {
        self.hub.as_ref().expect("hub")
    }

    fn signed_in(&self, login: &str) -> Browser<'static> {
        signed_in(self.hub().local_addr(), login)
    }

    /// Runs a statement on the Hub's own writing connection.
    fn pragma(&self, sql: String) {
        let store = self.hub().state().store().expect("store");
        store
            .write(move |tx| tx.query_row(&sql, [], |_| Ok(())).map_err(StoreError::from))
            .expect("pragma");
    }

    /// Leaves room for `pages` more pages of 4 KiB; the next one gets
    /// SQLITE_FULL, as on a full disk.
    fn room(&self, pages: i64) {
        let store = self.hub().state().store().expect("store");
        let count: i64 = store
            .read(|conn| {
                conn.query_row("PRAGMA page_count", [], |row| row.get(0))
                    .map_err(StoreError::from)
            })
            .expect("pages");
        self.pragma(format!("PRAGMA max_page_count = {}", count + pages));
    }

    /// Makes every later write fail, as a drive that went read-only does.
    /// Only a restart ends it.
    fn read_only(&self) {
        let store = self.hub().state().store().expect("store");
        store
            .write(|tx| {
                tx.execute_batch("PRAGMA query_only = ON")
                    .map_err(StoreError::from)
            })
            .expect("pragma");
    }

    fn count(&self, sql: &str) -> i64 {
        let store = self.hub().state().store().expect("store");
        store
            .read(|conn| {
                conn.query_row(sql, [], |row| row.get(0))
                    .map_err(StoreError::from)
            })
            .expect("count")
    }
}

struct Case {
    project: String,
    rule: String,
    reader: String,
}

impl Case {
    fn path(&self, rest: &str) -> String {
        format!("/api/v1/projects/{}/{rest}", self.project)
    }

    fn reads_rule(&self, who: &Asks<'_>) -> bool {
        let found = who.search(&self.project, "HOLD42");
        found.status == 200
            && docs(&found.json()) == [self.rule.as_str()]
            && found.body.contains("24 giờ")
    }
}

fn refused(reply: &Reply, status: u16, code: &str) {
    assert_eq!(
        (reply.status, reply.code().as_str()),
        (status, code),
        "{}",
        reply.body
    );
}

/// A text that needs about a hundred new pages.
fn long(word: &str) -> String {
    format!(
        "# Dài\n\n{}",
        format!("{word} một dòng dài để tốn chỗ.\n").repeat(9_000)
    )
}

/// Every writer is told that nothing was saved, and why; what was there
/// before is untouched; reading and refusing go on. With room again the
/// same request works.
#[test]
fn a_full_disk_refuses_writes_by_name_and_loses_nothing() {
    let (lab, case) = Lab::new();
    let (admin, a, b, x) = (
        lab.signed_in("admin1"),
        lab.signed_in("editora"),
        lab.signed_in("readerb"),
        lab.signed_in("outsider"),
    );
    let laptop = pair(&b, &case.project, "internal");
    let made = new_document(
        &a,
        &case.project,
        "notes/a.md",
        "# Ghi chú\n\nBản đầu.\n",
        false,
    );
    let draft = case.path(&format!("drafts/{}", string(&made["draft"]["id"])));
    let before = a.request("GET", &draft, None);
    let etag = before.header("etag").expect("etag").to_owned();
    let documents = lab.count("SELECT count(*) FROM documents");

    lab.room(0);
    let save = || {
        a.request_with(
            "PUT",
            &draft,
            &[("If-Match", &etag)],
            Some(&json!({ "content": long("MỚI") }).to_string()),
        )
    };
    refused(&save(), 503, "storage_full");
    let body = json!({ "path": "notes/b.md", "content": long("KHÁC") }).to_string();
    refused(
        &a.request("POST", &case.path("documents"), Some(&body)),
        503,
        "storage_full",
    );
    let after = a.request("GET", &draft, None);
    assert_eq!(
        (after.header("etag"), &after.body),
        (Some(etag.as_str()), &before.body)
    );
    assert_eq!(lab.count("SELECT count(*) FROM documents"), documents);

    // Reading does not need room. Neither does saying no.
    for who in [Asks::Person(&b), Asks::Device(&laptop)] {
        assert!(case.reads_rule(&who));
    }
    let source = b.request(
        "GET",
        &case.path(&format!("documents/{}/source", case.rule)),
        None,
    );
    assert_eq!((source.status, source.body.as_str()), (200, RULE));
    for _ in 0..50 {
        assert_eq!(Asks::Person(&x).search(&case.project, "HOLD42").status, 404);
    }
    assert_eq!(
        Browser::dev(b.addr)
            .request("GET", &case.path("documents"), None)
            .status,
        401
    );
    let mut wrong = Browser::dev(b.addr);
    assert!(wrong.login("readerb", "not the passphrase").status >= 400 && wrong.session.is_none());

    // Taking a right away either works or says that it did not.
    let removed = admin.request(
        "DELETE",
        &case.path(&format!("members/{}", case.reader)),
        None,
    );
    let still = case.reads_rule(&Asks::Person(&b));
    match removed.status {
        204 => assert!(!still, "removed, and still reading"),
        _ => {
            refused(&removed, 503, "storage_full");
            assert!(still);
        }
    }

    lab.room(100_000);
    assert_eq!(save().status, 200);
    assert!(a.request("GET", &draft, None).body.contains("MỚI"));
    let store = lab.hub().state().store().expect("store");
    store.integrity_check().expect("sound");
}

/// The disk fills up between accepting a publication and indexing it. The
/// job is not lost, not reported as done and not repeated: it waits, and
/// goes on by itself when there is room.
#[test]
fn a_publication_that_ran_out_of_room_waits_and_finishes_once() {
    let (lab, case) = Lab::new();
    let (a, b) = (lab.signed_in("editora"), lab.signed_in("readerb"));
    let next = format!(
        "{RULE}\nHOLD42: từ tháng sau là 48 giờ.\n\n{}",
        long("HOLD43")
    );
    let body = json!({ "content": next }).to_string();
    let made = wanted(
        a.request(
            "POST",
            &case.path(&format!("documents/{}/drafts", case.rule)),
            Some(&body),
        ),
        201,
    );
    lab.room(12);
    let key = uuid::Uuid::new_v4().to_string();
    let head = a.request("GET", &case.path(&format!("documents/{}", case.rule)), None);
    let ask = || {
        let body = json!({
            "draft_id": made["draft"]["id"],
            "base_revision_id": head.json()["document"]["head"]["revision_id"],
        });
        a.request_with(
            "POST",
            &case.path(&format!("documents/{}/publish", case.rule)),
            &[
                ("If-Match", head.header("etag").expect("etag")),
                ("Idempotency-Key", &key),
            ],
            Some(&body.to_string()),
        )
    };
    let accepted = ask();
    assert_eq!(accepted.status, 202, "{}", accepted.body);
    let job = accepted.header("location").expect("location").to_owned();
    std::thread::sleep(Duration::from_millis(1_500));
    let state = string(&a.request("GET", &job, None).json()["job"]["state"]);
    assert!(["queued", "indexing"].contains(&state.as_str()), "{state}");
    assert!(case.reads_rule(&Asks::Person(&b)));
    let served = Asks::Person(&b).search(&case.project, "HOLD42").body;
    assert!(
        !served.contains("48 giờ") && !served.contains("HOLD43"),
        "{served}"
    );
    assert_eq!(lab.count("SELECT count(*) FROM revisions"), 1);

    lab.room(100_000);
    assert_eq!(wait_job(&a, &job)["state"], "published");
    let again = ask();
    assert_eq!(
        again.json()["job"]["id"],
        accepted.json()["job"]["id"],
        "{}",
        again.body
    );
    assert_eq!(lab.count("SELECT count(*) FROM revisions"), 2);
    assert!(
        Asks::Person(&b)
            .search(&case.project, "HOLD43")
            .body
            .contains("HOLD43")
    );
}

/// The database takes no writes at all. An expired token stays expired, a
/// sign-in stays closed, and the refresh token that could not be exchanged
/// still works afterwards.
#[test]
fn a_database_without_writes_opens_nothing_and_uses_nothing_up() {
    let (mut lab, case) = Lab::new();
    lab.hub().state().set_test_clock(Some(T0));
    let (admin, a, b) = (
        lab.signed_in("admin1"),
        lab.signed_in("editora"),
        lab.signed_in("readerb"),
    );
    let laptop = pair(&b, &case.project, "internal");
    let refresh = |laptop: &Device, addr| {
        device(
            addr,
            "POST",
            "/api/v1/device/token",
            None,
            Some(json!({ "refresh_token": laptop.refresh })),
        )
    };
    assert!(case.reads_rule(&Asks::Device(&laptop)));

    lab.read_only();
    lab.hub().state().set_test_clock(Some(LATER));
    refused(
        &Asks::Device(&laptop).search(&case.project, "HOLD42"),
        401,
        "token_expired",
    );
    refused(&refresh(&laptop, b.addr), 503, "unavailable");
    let login = Browser::dev(b.addr).login("readerb", LAB_PASSWORD);
    assert_eq!((login.status, login.cookie("rag_session")), (503, None));
    let member = case.path(&format!("members/{}", case.reader));
    refused(&admin.request("DELETE", &member, None), 503, "unavailable");
    refused(
        &b.request(
            "POST",
            &format!("/api/v1/bindings/{}/revoke", laptop.binding),
            None,
        ),
        503,
        "unavailable",
    );
    let body = json!({ "path": "notes/b.md", "content": "# B\n" }).to_string();
    refused(
        &a.request("POST", &case.path("documents"), Some(&body)),
        503,
        "unavailable",
    );
    assert!(
        case.reads_rule(&Asks::Person(&b)),
        "an open page goes on reading"
    );

    lab.stop();
    lab.start();
    lab.hub().state().set_test_clock(Some(LATER));
    let addr = lab.hub().local_addr();
    let fresh = wanted(refresh(&laptop, addr), 200);
    let laptop = Device {
        addr,
        access: string(&fresh["access_token"]),
        refresh: string(&fresh["refresh_token"]),
        binding: laptop.binding,
    };
    assert!(case.reads_rule(&Asks::Device(&laptop)));
    assert_eq!(lab.count("SELECT count(*) FROM documents"), 1);
}

/// A damaged database is not opened. People and devices with good
/// credentials get an error, not the parts that still look whole.
#[test]
fn a_damaged_database_serves_nobody() {
    let (mut lab, case) = Lab::new();
    let b = lab.signed_in("readerb");
    let laptop = pair(&b, &case.project, "internal");
    publish(
        &lab.signed_in("admin1"),
        &case.project,
        "notes/long.md",
        &long("LAB"),
        false,
    );
    lab.stop();
    let file = lab.root.db_file();
    let mut bytes = std::fs::read(&file).expect("read");
    let from = bytes.len() / 3;
    bytes[from..from + 40_000].fill(0x5a);
    std::fs::write(&file, bytes).expect("write");

    lab.start();
    let addr = lab.hub().local_addr();
    let (status, ready) = common::get(addr, "/readyz");
    assert!(status == 503 && ready.contains("db_unavailable"), "{ready}");
    let page = Browser {
        addr,
        host: addr.to_string(),
        origin: format!("http://{addr}"),
        session: b.session.clone(),
        csrf: b.csrf.clone(),
        ..Browser::dev(addr)
    };
    let laptop = Device { addr, ..laptop };
    refused(
        &Asks::Person(&page).search(&case.project, "HOLD42"),
        503,
        "unavailable",
    );
    refused(
        &Asks::Device(&laptop).search(&case.project, "HOLD42"),
        503,
        "unavailable",
    );
    refused(
        &Browser::dev(addr).login("readerb", LAB_PASSWORD),
        503,
        "unavailable",
    );
    refused(
        &page.request("GET", &case.path("documents"), None),
        503,
        "unavailable",
    );
}

/// The console Hub writes its log to standard error. When whatever reads
/// it stops reading, the Hub goes on answering.
#[test]
fn a_log_nobody_reads_does_not_stop_the_hub() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut hub = spawn_hub_with(&dir.path().join("hub"), |command| {
        command.env("RAG_HUB_LOG", "debug").stderr(Stdio::piped());
    });
    assert_eq!(common::wait_until_settled(hub.addr).0, 200);
    // Each of these is one line of log.
    for n in 0..1_000 {
        let mut stream = TcpStream::connect(hub.addr).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        stream.write_all(b"no request\r\n\r\n").expect("write");
        let mut reply = Vec::new();
        stream
            .read_to_end(&mut reply)
            .unwrap_or_else(|error| panic!("the Hub stopped at connection {n}: {error}"));
    }
    assert_eq!(common::get(hub.addr, "/readyz").0, 200);
    // The pipe really was full: its 64 KiB are there to be read at once.
    let mut log = vec![0; 60 * 1024];
    let mut stderr = hub.child.stderr.take().expect("stderr");
    stderr.read_exact(&mut log).expect("a full pipe of log");
}
