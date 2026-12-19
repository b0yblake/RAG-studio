//! Tests against the real `rag-hub` executable.

mod common;

use std::io::{BufRead, BufReader};
use std::net::SocketAddr;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const EXE: &str = env!("CARGO_BIN_EXE_rag-hub");

struct HubProcess {
    child: Child,
    addr: SocketAddr,
}

impl Drop for HubProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn_hub(data_root: &std::path::Path) -> HubProcess {
    spawn_hub_with(data_root, |_| {})
}

fn spawn_hub_with(data_root: &std::path::Path, customize: impl FnOnce(&mut Command)) -> HubProcess {
    let mut command = Command::new(EXE);
    command
        .args(["run", "--bind", "127.0.0.1:0", "--data-root"])
        .arg(data_root)
        .env_remove("RAG_HUB_DATA_ROOT")
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    customize(&mut command);
    let mut child = command.spawn().expect("spawn rag-hub");
    let stdout = child.stdout.take().expect("stdout");
    let mut line = String::new();
    BufReader::new(stdout)
        .read_line(&mut line)
        .expect("read listening line");
    let addr = line
        .trim()
        .strip_prefix("listening http://")
        .unwrap_or_else(|| panic!("unexpected first line: {line:?}"))
        .parse()
        .expect("addr");
    HubProcess { child, addr }
}

fn run_to_exit(args: &[&str]) -> (i32, String) {
    let output = Command::new(EXE)
        .args(args)
        .env_remove("RAG_HUB_DATA_ROOT")
        .output()
        .expect("run rag-hub");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn second_process_on_the_same_data_root_exits_with_code_3() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("hub");
    let first = spawn_hub(&root);
    let (status, _) = common::wait_until_settled(first.addr);
    assert_eq!(status, 200);

    let root_arg = root.to_string_lossy().into_owned();
    let (code, stderr) = run_to_exit(&["run", "--bind", "127.0.0.1:0", "--data-root", &root_arg]);
    assert_eq!(code, 3, "stderr: {stderr}");
    assert!(stderr.contains("already holds"), "{stderr}");
    let (status, _) = common::get(first.addr, "/readyz");
    assert_eq!(status, 200, "the first Hub keeps serving");
}

#[test]
fn network_share_data_root_is_refused_with_code_4() {
    for root in [r"\\server\share\hub", r"\\?\UNC\server\share\hub"] {
        let started = Instant::now();
        let (code, stderr) = run_to_exit(&["run", "--bind", "127.0.0.1:0", "--data-root", root]);
        assert_eq!(code, 4, "{root}: {stderr}");
        assert!(stderr.contains("network share"), "{stderr}");
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "refusal must not wait on the network"
        );
    }
}

#[test]
fn non_loopback_bind_is_refused_with_code_4() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("hub").to_string_lossy().into_owned();
    let (code, stderr) = run_to_exit(&["run", "--bind", "0.0.0.0:0", "--data-root", &root]);
    assert_eq!(code, 4, "{stderr}");
    assert!(stderr.contains("not loopback"), "{stderr}");
}

#[test]
fn unknown_command_is_a_usage_error() {
    let (code, _) = run_to_exit(&["serve-everything"]);
    assert_eq!(code, 2);
}

#[cfg(windows)]
#[test]
fn service_mode_outside_the_service_manager_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("hub").to_string_lossy().into_owned();
    let (code, stderr) = run_to_exit(&["service", "--bind", "127.0.0.1:0", "--data-root", &root]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("must be started by Windows"), "{stderr}");
}

/// Console mode: Ctrl+Break reaches the Hub's stop handler, which finishes
/// requests and writes, exits 0 and releases the data root.
#[cfg(windows)]
#[test]
fn ctrl_break_stops_the_console_hub_cleanly() {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, GenerateConsoleCtrlEvent};
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("hub");
    let mut hub = spawn_hub_with(&root, |command| {
        command.creation_flags(CREATE_NEW_PROCESS_GROUP);
    });
    let (status, _) = common::wait_until_settled(hub.addr);
    assert_eq!(status, 200);

    // SAFETY: plain Win32 call; the group id is the child's process id
    // because it was created with CREATE_NEW_PROCESS_GROUP.
    let sent = unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, hub.child.id()) };
    assert_ne!(
        sent,
        0,
        "GenerateConsoleCtrlEvent failed (no shared console?): {}",
        std::io::Error::last_os_error()
    );

    let started = Instant::now();
    let exit = loop {
        if let Some(exit) = hub.child.try_wait().expect("try_wait") {
            break exit;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "hub did not stop after Ctrl+Break"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(exit.code(), Some(0), "clean stop exits 0");

    // The data root is free again: a new Hub starts and becomes ready.
    let again = spawn_hub(&root);
    let (status, body) = common::wait_until_settled(again.addr);
    assert_eq!(status, 200, "{body}");
}

#[test]
fn killed_hub_restarts_on_the_same_data_root_with_an_intact_database() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("hub");
    {
        let first = spawn_hub(&root);
        let (status, _) = common::wait_until_settled(first.addr);
        assert_eq!(status, 200);
        // Dropping kills the process without a clean stop (crash).
    }
    let started = Instant::now();
    let second = spawn_hub(&root);
    let (status, body) = common::wait_until_settled(second.addr);
    assert_eq!(status, 200, "{body}");
    assert!(started.elapsed() < Duration::from_secs(20));
}

const LAB_PASSWORD: &str = "lab only passphrase 0001";

fn create_operator(
    data_root: &std::path::Path,
    login: &str,
    stdin_text: &str,
) -> (i32, String, String) {
    use std::io::Write;
    let mut child = Command::new(EXE)
        .args([
            "admin",
            "create-operator",
            "--password-stdin",
            "--login",
            login,
            "--data-root",
        ])
        .arg(data_root)
        .env_remove("RAG_HUB_DATA_ROOT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn admin");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin_text.as_bytes())
        .expect("write stdin");
    let output = child.wait_with_output().expect("admin output");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn create_operator_needs_a_strong_password_and_a_stopped_hub() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("hub");
    let (code, _, err) = create_operator(&root, "operator", "short\n");
    assert_eq!(code, 2, "weak password refused: {err}");
    let (code, _, err) = create_operator(&root, "operator", "\n");
    assert_eq!(code, 2, "empty password refused: {err}");
    let (code, out, err) = create_operator(&root, "operator", &format!("{LAB_PASSWORD}\r\n"));
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("created operator operator ("), "{out}");
    assert!(!out.contains(LAB_PASSWORD) && !err.contains(LAB_PASSWORD));
    let (code, _, err) = create_operator(&root, "OPERATOR", &format!("{LAB_PASSWORD}\n"));
    assert_eq!(code, 2, "duplicate login refused: {err}");

    let _hub = spawn_hub(&root);
    let (code, _, err) = create_operator(&root, "second-op", &format!("{LAB_PASSWORD}\n"));
    assert_eq!(code, 3, "the running Hub holds the data root: {err}");
}

#[test]
fn logs_never_contain_passwords_cookies_or_csrf_tokens() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("hub");
    assert_eq!(
        create_operator(&root, "operator", &format!("{LAB_PASSWORD}\n")).0,
        0
    );
    let log_path = dir.path().join("hub.log");
    let log = std::fs::File::create(&log_path).expect("log file");
    let hub = spawn_hub_with(&root, |command| {
        command.env("RAG_HUB_LOG", "trace").stderr(Stdio::from(log));
    });
    assert_eq!(common::wait_until_settled(hub.addr).0, 200, "hub ready");
    let mut browser = common::Browser::dev(hub.addr);
    assert_eq!(
        browser.login("operator", "wrong passphrase 98765").status,
        401
    );
    let reply = browser.login("operator", LAB_PASSWORD);
    assert_eq!(reply.status, 200, "{}", reply.body);
    let token = browser.session.clone().expect("token");
    let csrf = browser.csrf.clone().expect("csrf");
    assert_eq!(browser.request("GET", "/api/v1/me", None).status, 200);
    let body = serde_json::json!({ "current_password": LAB_PASSWORD, "new_password": "next lab passphrase 0002" }).to_string();
    assert_eq!(
        browser
            .request("POST", "/api/v1/me/password", Some(&body))
            .status,
        204
    );
    assert_eq!(
        browser.request("POST", "/api/v1/auth/logout", None).status,
        204
    );
    drop(hub);

    let text = std::fs::read_to_string(&log_path).expect("read log");
    assert!(text.contains("hub listening"), "the log was captured");
    for secret in [
        LAB_PASSWORD,
        "wrong passphrase 98765",
        "next lab passphrase 0002",
        token.as_str(),
        csrf.as_str(),
    ] {
        assert!(!text.contains(secret), "log holds a secret");
    }
    assert!(
        !text.to_ascii_lowercase().contains("cookie:"),
        "no raw Cookie header in logs"
    );
}

/// L03: at trace level, the log holds neither the search query, nor the
/// document text, nor the publish `Idempotency-Key`.
#[test]
fn logs_never_contain_search_queries_document_text_or_retry_keys() {
    use serde_json::json;
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("hub");
    assert_eq!(
        create_operator(&root, "operator", &format!("{LAB_PASSWORD}\n")).0,
        0
    );
    let log_path = dir.path().join("hub.log");
    let log = std::fs::File::create(&log_path).expect("log file");
    let hub = spawn_hub_with(&root, |command| {
        command.env("RAG_HUB_LOG", "trace").stderr(Stdio::from(log));
    });
    assert_eq!(common::wait_until_settled(hub.addr).0, 200, "hub ready");
    let mut op = common::Browser::dev(hub.addr);
    assert_eq!(op.login("operator", LAB_PASSWORD).status, 200);
    let body = json!({ "login": "admin1", "display_name": "admin1", "password": LAB_PASSWORD });
    let reply = op.request("POST", "/api/v1/users", Some(&body.to_string()));
    assert_eq!(reply.status, 201, "{}", reply.body);
    let admin_id = reply.json()["user"]["id"].as_str().expect("id").to_owned();
    let body = json!({ "name": "Lab", "admin_user_id": admin_id }).to_string();
    let reply = op.request("POST", "/api/v1/projects", Some(&body));
    assert_eq!(reply.status, 201, "{}", reply.body);
    let project = reply.json()["project"]["id"]
        .as_str()
        .expect("id")
        .to_owned();

    let mut admin = common::Browser::dev(hub.addr);
    assert_eq!(admin.login("admin1", LAB_PASSWORD).status, 200);
    let text = "# Quy định\n\n## Lưu kết quả\nDOCTEXT5521 giữ kết quả trong 48 giờ.\n";
    let body = json!({ "path": "rules/keep.md", "content": text }).to_string();
    let reply = admin.request(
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
    let meta = admin.request(
        "GET",
        &format!("/api/v1/projects/{project}/documents/{doc}"),
        None,
    );
    let etag = meta.header("etag").expect("etag").to_owned();
    let key = "lab-retry-key-RK90417";
    let reply = admin.request_with(
        "POST",
        &format!("/api/v1/projects/{project}/documents/{doc}/publish"),
        &[("If-Match", &etag), ("Idempotency-Key", key)],
        Some(&json!({ "draft_id": draft, "base_revision_id": null }).to_string()),
    );
    assert_eq!(reply.status, 202, "{}", reply.body);
    let location = reply.header("location").expect("location").to_owned();
    let started = std::time::Instant::now();
    loop {
        let job = admin.request("GET", &location, None).json()["job"]["state"].clone();
        if job == "published" {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "job: {job}");
        std::thread::sleep(Duration::from_millis(20));
    }
    let query = "QMARK7731 tra cuu rieng";
    let search = format!("/api/v1/projects/{project}/search");
    let reply = admin.request(
        "POST",
        &search,
        Some(&json!({ "query": query }).to_string()),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    let found = admin.request(
        "POST",
        &search,
        Some(&json!({ "query": "DOCTEXT5521" }).to_string()),
    );
    assert_eq!(
        found.json()["hits"][0]["locator"]["line_start"],
        4,
        "{}",
        found.body
    );
    // Opening the chunk and the status log neither the text nor a cursor.
    let snapshot = found.json()["snapshot"]
        .as_str()
        .expect("snapshot")
        .to_owned();
    let chunk = found.json()["hits"][0]["chunk_id"]
        .as_str()
        .expect("chunk")
        .to_owned();
    let window = admin.request(
        "GET",
        &format!("/api/v1/projects/{project}/snapshots/{snapshot}/chunks/{chunk}"),
        None,
    );
    assert_eq!(window.status, 200, "{}", window.body);
    assert!(window.body.contains("DOCTEXT5521"));
    let refused = admin.request(
        "GET",
        &format!(
            "/api/v1/projects/{project}/snapshots/{snapshot}/chunks/{chunk}?cursor=CURSOR8813.1.0"
        ),
        None,
    );
    assert_eq!(refused.status, 400, "{}", refused.body);
    let status = admin.request("GET", &format!("/api/v1/projects/{project}/status"), None);
    assert_eq!(status.status, 200, "{}", status.body);
    drop(hub);

    let log = std::fs::read_to_string(&log_path).expect("read log");
    assert!(log.contains("hub listening"), "the log was captured");
    for kept_out in [
        "QMARK7731",
        "tra cuu rieng",
        "DOCTEXT5521",
        "48 giờ",
        "CURSOR8813",
        key,
    ] {
        assert!(!log.contains(kept_out), "log holds {kept_out:?}");
    }
}

/// Signs in, returning the browser.
fn signed_in(addr: SocketAddr, login: &str) -> common::Browser<'static> {
    let mut browser = common::Browser::dev(addr);
    let reply = browser.login(login, LAB_PASSWORD);
    assert_eq!(reply.status, 200, "{}", reply.body);
    browser
}

/// `POST …/publish` that may lose its reply when the Hub dies right after
/// committing the job (the worker can win the race to the fail point).
fn post_publish(
    who: &common::Browser<'_>,
    project: &str,
    doc: &str,
    draft: &str,
    etag: &str,
    key: &str,
) -> std::io::Result<common::Reply> {
    let cookie = format!("rag_session={}", who.session.as_deref().expect("session"));
    let csrf = who.csrf.clone().expect("csrf");
    common::send(
        who.addr,
        None,
        &who.host,
        "POST",
        &format!("/api/v1/projects/{project}/documents/{doc}/publish"),
        &[
            ("Cookie", &cookie),
            ("Origin", &who.origin),
            ("X-CSRF-Token", &csrf),
            ("If-Match", etag),
            ("Idempotency-Key", key),
        ],
        Some(
            &serde_json::json!({ "draft_id": draft, "base_revision_id": serde_json::Value::Null })
                .to_string(),
        ),
    )
}

fn wait_published(who: &common::Browser<'_>, location: &str) -> serde_json::Value {
    let started = Instant::now();
    loop {
        let job = who.request("GET", location, None).json()["job"].clone();
        match job["state"].as_str() {
            Some("queued" | "indexing" | "validating") => {}
            _ => return job,
        }
        assert!(started.elapsed() < Duration::from_secs(20), "job: {job}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// L03-T04: the real Hub process dies at each worker step (debug build,
/// `RAG_HUB_FAILPOINT`, exit 86, as a kill would); restarted, it finishes
/// the publish once, and a retry with the same key finds the same job.
#[test]
fn a_hub_killed_at_each_worker_step_finishes_the_publish_after_restart() {
    use serde_json::json;
    for point in ["after_claim", "after_index", "during_activation"] {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("hub");
        assert_eq!(
            create_operator(&root, "operator", &format!("{LAB_PASSWORD}\n")).0,
            0
        );
        let text = "# Lưu kết quả\n\n## Thời hạn\nKILL7 giữ kết quả trong 24 giờ.\n";
        // A first Hub sets up a project with one published document and a
        // new draft, then stops.
        let (project, doc, draft, etag) = {
            let hub = spawn_hub(&root);
            assert_eq!(common::wait_until_settled(hub.addr).0, 200);
            let op = signed_in(hub.addr, "operator");
            let body =
                json!({ "login": "admin1", "display_name": "admin1", "password": LAB_PASSWORD });
            let reply = op.request("POST", "/api/v1/users", Some(&body.to_string()));
            let admin_id = reply.json()["user"]["id"].as_str().expect("id").to_owned();
            let body = json!({ "name": "Lab", "admin_user_id": admin_id }).to_string();
            let reply = op.request("POST", "/api/v1/projects", Some(&body));
            let project = reply.json()["project"]["id"]
                .as_str()
                .expect("id")
                .to_owned();
            let admin = signed_in(hub.addr, "admin1");
            let reply = admin.request(
                "POST",
                &format!("/api/v1/projects/{project}/documents"),
                Some(&json!({ "path": "policy/keep.md", "content": text }).to_string()),
            );
            assert_eq!(reply.status, 201, "{}", reply.body);
            let doc = reply.json()["document"]["id"]
                .as_str()
                .expect("id")
                .to_owned();
            let first = reply.json()["draft"]["id"].as_str().expect("id").to_owned();
            let meta = admin.request(
                "GET",
                &format!("/api/v1/projects/{project}/documents/{doc}"),
                None,
            );
            let etag = meta.header("etag").expect("etag").to_owned();
            let reply = post_publish(&admin, &project, &doc, &first, &etag, "setup-key-0001")
                .expect("publish");
            assert_eq!(reply.status, 202, "{}", reply.body);
            let job = wait_published(&admin, reply.header("location").expect("location"));
            assert_eq!(job["state"], "published");
            let reply = admin.request(
                "POST",
                &format!("/api/v1/projects/{project}/documents/{doc}/drafts"),
                Some(&json!({ "content": text.replace("24 giờ", "48 giờ") }).to_string()),
            );
            assert_eq!(reply.status, 201, "{}", reply.body);
            let draft = reply.json()["draft"]["id"].as_str().expect("id").to_owned();
            let meta = admin.request(
                "GET",
                &format!("/api/v1/projects/{project}/documents/{doc}"),
                None,
            );
            let etag = meta.header("etag").expect("etag").to_owned();
            (project, doc, draft, etag)
        };
        // Base must be the published head for the publish of the new draft.
        let key = format!("kill-{point}-0001");

        let mut armed = spawn_hub_with(&root, |command| {
            command.env("RAG_HUB_FAILPOINT", point);
        });
        assert_eq!(common::wait_until_settled(armed.addr).0, 200);
        let admin = signed_in(armed.addr, "admin1");
        let head = admin
            .request(
                "GET",
                &format!("/api/v1/projects/{project}/documents/{doc}"),
                None,
            )
            .json()["document"]["head"]["revision_id"]
            .clone();
        let send = |who: &common::Browser<'_>| {
            let cookie = format!("rag_session={}", who.session.as_deref().expect("session"));
            let csrf = who.csrf.clone().expect("csrf");
            common::send(
                who.addr,
                None,
                &who.host,
                "POST",
                &format!("/api/v1/projects/{project}/documents/{doc}/publish"),
                &[
                    ("Cookie", &cookie),
                    ("Origin", &who.origin),
                    ("X-CSRF-Token", &csrf),
                    ("If-Match", &etag),
                    ("Idempotency-Key", &key),
                ],
                Some(&json!({ "draft_id": draft, "base_revision_id": head }).to_string()),
            )
        };
        let _ = send(&admin);
        let started = Instant::now();
        let code = loop {
            if let Some(status) = armed.child.try_wait().expect("wait") {
                break status.code();
            }
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "{point}: still running"
            );
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(code, Some(86), "{point}: stopped at the fail point");
        drop(armed);

        // Restarted without the fail point: the same key finds the same job,
        // which completes once.
        let hub = spawn_hub(&root);
        assert_eq!(common::wait_until_settled(hub.addr).0, 200, "{point}");
        let admin = signed_in(hub.addr, "admin1");
        let retry = send(&admin).expect("retry");
        assert_eq!(retry.status, 202, "{point}: {}", retry.body);
        assert_eq!(retry.json()["replayed"], true, "{point}: one job only");
        let job = wait_published(&admin, retry.header("location").expect("location"));
        assert_eq!(job["state"], "published", "{point}: {job}");
        let revision = job["revision_id"].as_str().expect("revision").to_owned();
        let meta = admin.request(
            "GET",
            &format!("/api/v1/projects/{project}/documents/{doc}"),
            None,
        );
        assert_eq!(
            meta.json()["document"]["head"]["revision_id"],
            revision.as_str()
        );
        let found = admin.request(
            "POST",
            &format!("/api/v1/projects/{project}/search"),
            Some(&json!({ "query": "KILL7", "k": 10 }).to_string()),
        );
        let hits = found.json()["hits"].clone();
        assert_eq!(hits.as_array().map(Vec::len), Some(1), "{point}: {hits}");
        assert_eq!(hits[0]["revision"], revision.as_str());
        assert!(
            hits[0]["excerpt"]
                .as_str()
                .expect("excerpt")
                .contains("48 giờ")
        );
    }
}
