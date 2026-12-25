//! L05-T02 end to end on loopback: the real `rag-bridge` binary against an
//! in-process Hub (`dev` profile). The pairing code goes through stdin, the
//! credential is stored with DPAPI and never in clear, an expired access
//! token is renewed by rotation, concurrent renewals do not trip reuse
//! detection, tokens survive a Hub restart, revoking one device leaves the
//! others working, and a binding past its lifetime asks to pair again.
//! L06-T03: `connect` previews and approves folders, `disconnect` releases
//! them and revokes the binding at the Hub with its own credential once the
//! last folder is gone.
//! Lab accounts and fixture text only; the Hub clock is fixed.
#![cfg(windows)]

#[path = "../../hub/tests/common/mod.rs"]
mod common;

use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use common::Browser;
use rag_bridge::hub::{EXIT_NETWORK, EXIT_OK, EXIT_PAIR_AGAIN, EXIT_USAGE};
use rag_bridge::secrets::DPAPI_HEADER;
use rag_bridge::store::{Home, canonical_dir};
use rag_hub::runtime::NetProfile;
use rag_hub::{Hub, HubConfig, RunningHub};
use serde_json::{Value, json};

const PASSWORD: &str = "lab only passphrase 0001";
const T0: &str = "2026-06-01T00:00:00Z";
/// One hour and one second later: every access token of T0 has expired.
const T1: &str = "2026-06-01T01:00:01Z";
/// Another hour later.
const T2: &str = "2026-06-01T02:00:02Z";
/// Past the 30-day binding lifetime.
const T_LATE: &str = "2026-07-02T00:00:00Z";
const P1_TEXT: &str = "# Đối soát\n\n## Nội bộ\nALPHA731 được xử lý sau 24 giờ.\n";
const P2_TEXT: &str = "# Đối soát\n\n## Liên ngân hàng\nBRAVO942 được xử lý sau 10 phút.\n";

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

    /// Stops the Hub and starts it again on the same address and data root.
    fn restart(&mut self) {
        if let Some(hub) = self.hub.take() {
            self.rt.block_on(hub.shutdown()).expect("shutdown");
        }
        let hub = start(&self.rt, &self.root, self.addr);
        assert_eq!(hub.local_addr(), self.addr);
        self.hub = Some(hub);
    }

    fn clock(&self, utc: &str) {
        self.hub
            .as_ref()
            .expect("hub")
            .state()
            .set_test_clock(Some(utc));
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

static KEYS: AtomicUsize = AtomicUsize::new(0);

fn publish_new(who: &Browser<'_>, project: &str, text: &str) {
    let body = json!({ "path": "business/payment.md", "content": text }).to_string();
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
    let meta = who.request(
        "GET",
        &format!("/api/v1/projects/{project}/documents/{doc}"),
        None,
    );
    let etag = meta.header("etag").expect("etag").to_owned();
    let base = meta.json()["document"]["head"]["revision_id"].clone();
    let key = format!(
        "bridge-test-{}-{}",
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
    let location = reply.header("location").expect("location").to_owned();
    let started = Instant::now();
    loop {
        let job = who.request("GET", &location, None).json()["job"].clone();
        match job["state"].as_str() {
            Some("published") => return,
            Some("queued" | "indexing" | "validating") => {}
            _ => panic!("job failed: {job}"),
        }
        assert!(started.elapsed() < Duration::from_secs(20), "job stuck");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// admin1 runs P1, admin2 runs P2; reader B reads P1, reader C reads P2.
struct Team {
    lab: Lab,
    reader_b: Browser<'static>,
    reader_c: Browser<'static>,
    p1: String,
    p2: String,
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
    publish_new(&admin1, &p1, P1_TEXT);
    publish_new(&admin2, &p2, P2_TEXT);
    Team {
        reader_b: lab.signed_in("readerb"),
        reader_c: lab.signed_in("readerc"),
        lab,
        p1,
        p2,
    }
}

// --------------------------------------------------------------- bridge ----

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Run {
    fn json(&self) -> Value {
        serde_json::from_str(self.stdout.trim())
            .unwrap_or_else(|error| panic!("stdout not JSON ({error}): {}", self.stdout))
    }

    fn ok(self, what: &str) -> Self {
        assert_eq!(self.code, EXIT_OK, "{what}: {}", self.stderr);
        self
    }
}

impl From<Output> for Run {
    fn from(output: Output) -> Self {
        Self {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }
}

fn spawn(home: &Path, args: &[&str]) -> Child {
    spawn_with(home, args, &[])
}

fn spawn_with(home: &Path, args: &[&str], env: &[(&str, &str)]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_rag-bridge"))
        .args(args)
        .env("RAG_BRIDGE_HOME", home)
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn rag-bridge")
}

/// Four processes that reach their renewal at the same instant (a debug
/// build waits for `RAG_BRIDGE_TEST_RENEW_AT_MS` before renewing).
fn together(home: &Path, args: &[&str]) -> Vec<Child> {
    let at = in_ms(1500);
    (0..4)
        .map(|_| spawn_with(home, args, &[("RAG_BRIDGE_TEST_RENEW_AT_MS", &at)]))
        .collect()
}

/// The Unix time in milliseconds `ahead` ms from now.
fn in_ms(ahead: u128) -> String {
    (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time")
        .as_millis()
        + ahead)
        .to_string()
}

fn bridge(home: &Path, args: &[&str], stdin: &str) -> Run {
    let mut child = spawn(home, args);
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin.as_bytes())
        .expect("write stdin");
    Run::from(child.wait_with_output().expect("wait"))
}

struct Paired {
    binding: String,
    code: String,
    run: Run,
}

/// The person asks for a code on the Web page, types it into `rag-bridge
/// pair` on the device (stdin), sees the device claim it and confirms.
fn pair(lab: &Lab, person: &Browser<'_>, home: &Path, project: &str, label: &str) -> Paired {
    pair_on(lab, person, home, project, label, "internal")
}

fn pair_on(
    lab: &Lab,
    person: &Browser<'_>,
    home: &Path,
    project: &str,
    label: &str,
    channel: &str,
) -> Paired {
    let body = json!({ "project_id": project, "channel": channel, "device_label": label });
    let issued = person.request("POST", "/api/v1/pairings", Some(&body.to_string()));
    assert_eq!(issued.status, 201, "{}", issued.body);
    let pairing = issued.json()["pairing"].clone();
    let (id, code) = (
        pairing["id"].as_str().expect("id").to_owned(),
        pairing["code"].as_str().expect("code").to_owned(),
    );
    let hub = lab.hub_url();
    let device_name = format!("{label}-PC");
    let mut child = spawn(
        home,
        &[
            "pair",
            "--hub",
            &hub,
            "--project",
            project,
            "--device-name",
            &device_name,
        ],
    );
    {
        let mut stdin = child.stdin.take().expect("stdin");
        stdin
            .write_all(format!("{code}\n").as_bytes())
            .expect("type code");
    }
    let started = Instant::now();
    loop {
        let shown = person.request("GET", &format!("/api/v1/pairings/{id}"), None);
        assert_eq!(shown.status, 200, "{}", shown.body);
        if shown.json()["pairing"]["state"] == "claimed" {
            assert_eq!(shown.json()["pairing"]["device_name"], device_name.as_str());
            break;
        }
        if let Some(status) = child.try_wait().expect("try_wait") {
            let run = Run::from(child.wait_with_output().expect("output"));
            panic!("pair exited early ({status}): {}", run.stderr);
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
    let run = Run::from(child.wait_with_output().expect("pair output")).ok("pair");
    let reply = run.json();
    assert_eq!(reply["status"], "paired");
    assert_eq!(reply["project_id"], project);
    assert_eq!(reply["channel"], channel);
    assert_eq!(reply["hub"], hub.as_str());
    Paired {
        binding: reply["binding_id"].as_str().expect("binding").to_owned(),
        code,
        run,
    }
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).expect("read_dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            out.extend(files(&path));
        } else {
            out.push(path);
        }
    }
    out
}

fn files_containing(dir: &Path, needle: &[u8]) -> Vec<PathBuf> {
    files(dir)
        .into_iter()
        .filter(|path| {
            let bytes = std::fs::read(path).expect("read");
            bytes.windows(needle.len()).any(|w| w == needle)
        })
        .collect()
}

fn binding_status(person: &Browser<'_>, binding: &str) -> String {
    let reply = person.request("GET", "/api/v1/bindings", None);
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply.json()["bindings"]
        .as_array()
        .expect("bindings")
        .iter()
        .find(|b| b["id"] == binding)
        .map(|b| b["status"].as_str().unwrap_or_default().to_owned())
        .unwrap_or_default()
}

fn hits(run: &Run) -> Vec<Value> {
    run.json()["hits"].as_array().cloned().unwrap_or_default()
}

// ---------------------------------------------------------------- tests ----

#[test]
fn the_bridge_pairs_reads_renews_and_survives_restart_and_revocation() {
    let mut t = team();
    t.lab.clock(T0);
    let homes = tempfile::tempdir().expect("homes");
    let (b1, b2, c) = (
        homes.path().join("b1"),
        homes.path().join("b2"),
        homes.path().join("c"),
    );

    // A code typed as an argument is refused before anything is sent.
    let refused = bridge(
        &b1,
        &[
            "pair",
            "--hub",
            &t.lab.hub_url(),
            "--project",
            &t.p1,
            "--device-name",
            "B",
            "--code",
            "ABCDE-12345",
        ],
        "",
    );
    assert_eq!(refused.code, EXIT_USAGE, "{}", refused.stderr);

    // Pairing through stdin; nothing secret is printed or stored in clear.
    let first = pair(&t.lab, &t.reader_b, &b1, &t.p1, "LaptopB");
    for text in [&first.run.stdout, &first.run.stderr] {
        assert!(!text.contains("rgd_"), "token printed: {text}");
        assert!(!text.contains(&first.code), "code printed: {text}");
    }
    let blob =
        std::fs::read(b1.join("secrets").join(format!("{}.dpapi", first.binding))).expect("blob");
    assert!(blob.starts_with(&DPAPI_HEADER), "not a DPAPI blob");
    for needle in [
        b"rgd_a_".as_slice(),
        b"rgd_r_",
        b"access_token",
        first.code.as_bytes(),
    ] {
        assert!(
            files_containing(&b1, needle).is_empty(),
            "{} found in the bridge home",
            String::from_utf8_lossy(needle)
        );
    }
    let stored = Home::at(b1.clone())
        .read_secrets(&first.binding)
        .expect("secrets");
    assert!(stored.access_token.starts_with("rgd_a_"));
    assert_eq!(binding_status(&t.reader_b, &first.binding), "active");

    // Reads of the bound project: status, search, chunk.
    bridge(&b1, &["status"], "").ok("status");
    let found = bridge(&b1, &["search", "--k", "3"], "ALPHA731\n").ok("search");
    let hit = hits(&found).first().cloned().expect("a hit");
    assert!(found.stdout.contains("ALPHA731"), "{}", found.stdout);
    let snapshot = found.json()["snapshot"]
        .as_str()
        .expect("snapshot")
        .to_owned();
    let chunk = bridge(
        &b1,
        &[
            "chunk",
            "--snapshot",
            &snapshot,
            "--chunk",
            hit["chunk_id"].as_str().expect("chunk"),
        ],
        "",
    )
    .ok("chunk");
    assert!(chunk.stdout.contains("ALPHA731"), "{}", chunk.stdout);
    // Only its own project: there is no binding for P2 here.
    assert_eq!(
        bridge(&b1, &["status", "--project", &t.p2], "").code,
        EXIT_PAIR_AGAIN
    );

    // An hour later the access token has expired: the bridge rotates it.
    t.lab.clock(T1);
    let before = Home::at(b1.clone())
        .read_secrets(&first.binding)
        .expect("s");
    bridge(&b1, &["status"], "").ok("status after expiry");
    let after = Home::at(b1.clone())
        .read_secrets(&first.binding)
        .expect("s");
    assert_ne!(before.access_token.as_str(), after.access_token.as_str());
    assert_ne!(before.refresh_token.as_str(), after.refresh_token.as_str());
    let record = &Home::at(b1.clone()).load().expect("records")[0];
    assert!(
        record.access_expires_at.starts_with("2026-06-01T02:00:01"),
        "{record:?}"
    );

    // Renewals started at the same moment take turns: none presents a used
    // refresh token, so the Hub does not revoke the binding.
    let racers = together(&b1, &["renew"]);
    for racer in racers {
        Run::from(racer.wait_with_output().expect("renew")).ok("concurrent renew");
    }
    assert_eq!(binding_status(&t.reader_b, &first.binding), "active");
    bridge(&b1, &["status"], "").ok("status after renewals");

    // Another hour: reads that all find the token expired at once renew it
    // once; the others reread the store under the lock and use the new one.
    t.lab.clock(T2);
    let readers = together(&b1, &["status"]);
    for reader in readers {
        Run::from(reader.wait_with_output().expect("status")).ok("concurrent expired reads");
    }
    assert_eq!(binding_status(&t.reader_b, &first.binding), "active");

    // Reads that took the access token from the store just before another
    // process renewed it: the Hub answers `credential_revoked` for the
    // replaced token; they reread the store and go on with the new one.
    let (read_at, renew_at) = (in_ms(2500), in_ms(1500));
    let late_readers: Vec<Child> = (0..3)
        .map(|_| {
            spawn_with(
                &b1,
                &["status"],
                &[("RAG_BRIDGE_TEST_READ_AT_MS", &read_at)],
            )
        })
        .collect();
    std::thread::sleep(Duration::from_millis(500));
    let renewer = spawn_with(
        &b1,
        &["renew"],
        &[("RAG_BRIDGE_TEST_RENEW_AT_MS", &renew_at)],
    );
    Run::from(renewer.wait_with_output().expect("renew")).ok("renew under readers");
    for reader in late_readers {
        Run::from(reader.wait_with_output().expect("status")).ok("read with a replaced token");
    }
    assert_eq!(binding_status(&t.reader_b, &first.binding), "active");

    // A second device of B on P1, and C's device on P2.
    let second = pair(&t.lab, &t.reader_b, &b2, &t.p1, "DesktopB");
    let third = pair(&t.lab, &t.reader_c, &c, &t.p2, "LaptopC");
    let other = bridge(&c, &["search", "--query", "ALPHA731"], "").ok("C search");
    assert!(
        hits(&other).is_empty(),
        "P1 text reached P2: {}",
        other.stdout
    );
    let own = bridge(&c, &["search", "--query", "BRAVO942"], "").ok("C search own");
    assert!(!hits(&own).is_empty(), "{}", own.stdout);

    // Tokens survive a Hub restart.
    t.lab.restart();
    t.lab.clock(T2);
    let reader_b = t.lab.signed_in("readerb");
    for home in [&b1, &b2, &c] {
        bridge(home, &["status"], "").ok("status after restart");
    }

    // Revoking the first device stops it on its next request only.
    let revoked = reader_b.request(
        "POST",
        &format!("/api/v1/bindings/{}/revoke", first.binding),
        None,
    );
    assert!(revoked.status < 300, "{}", revoked.body);
    let stopped = bridge(&b1, &["status"], "");
    assert_eq!(stopped.code, EXIT_PAIR_AGAIN, "{}", stopped.stderr);
    assert!(
        stopped.stderr.contains("credential_revoked"),
        "{}",
        stopped.stderr
    );
    bridge(&b2, &["status"], "").ok("other device of B");
    bridge(&c, &["status"], "").ok("device of C");
    assert_eq!(binding_status(&reader_b, &second.binding), "active");

    // Forgetting removes the binding and its sealed credential locally.
    let forgotten = bridge(&b1, &["forget", "--binding", &first.binding], "").ok("forget");
    assert_eq!(forgotten.json()["status"], "forgotten");
    assert!(files_containing(&b1, first.binding.as_bytes()).is_empty());
    // Only the (now empty) list and its lock file stay; neither names it.
    assert_eq!(
        files(&b1),
        vec![b1.join("bindings.json"), b1.join("bindings.lock")]
    );
    assert_eq!(
        bridge(&b1, &["list"], "").ok("list").json()["bindings"],
        json!([])
    );

    // Past the binding lifetime the device must be paired again.
    t.lab.clock(T_LATE);
    let late = bridge(&b2, &["status"], "");
    assert_eq!(late.code, EXIT_PAIR_AGAIN, "{}", late.stderr);
    assert!(
        late.stderr.contains("credential_expired"),
        "{}",
        late.stderr
    );
    let late_renew = bridge(&c, &["renew"], "");
    assert_eq!(late_renew.code, EXIT_PAIR_AGAIN, "{}", late_renew.stderr);
    let reader_c = t.lab.signed_in("readerc");
    assert_eq!(binding_status(&reader_c, &third.binding), "expired");
}

/// `connect` and `disconnect` on the real binary, with no Claude Code CLI
/// to find (PATH and the profile point at an empty folder): the CLI part
/// runs against a fake `claude` in `scripts/smoke-mcp.ps1`.
#[test]
fn connect_and_disconnect_release_folders_and_revoke_at_the_hub() {
    let mut t = team();
    t.lab.clock(T0);
    let tmp = tempfile::tempdir().expect("tmp");
    let nowhere = tmp.path().join("nowhere");
    let (repo_a, repo_b) = (tmp.path().join("repo-a"), tmp.path().join("repo-b"));
    let exe = tmp.path().join("bin").join("rag-mcp.exe");
    for dir in [&nowhere, &repo_a, &repo_b, &tmp.path().join("bin")] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    std::fs::write(&exe, b"stand-in").expect("exe");
    // Claude Code needs the cloud channel: P1's admin opens it.
    let admin1 = t.lab.signed_in("admin1");
    let opened = admin1.request(
        "PUT",
        &format!("/api/v1/projects/{}/channels", t.p1),
        Some(&json!({ "channels": ["claude_cloud"] }).to_string()),
    );
    assert_eq!(opened.status, 200, "{}", opened.body);
    let (b0, b1, b2) = (
        tmp.path().join("b0"),
        tmp.path().join("b1"),
        tmp.path().join("b2"),
    );
    let inside = pair(&t.lab, &t.reader_b, &b0, &t.p1, "InsideB");
    let first = pair_on(&t.lab, &t.reader_b, &b1, &t.p1, "LaptopB", "claude_cloud");
    let second = pair_on(&t.lab, &t.reader_b, &b2, &t.p1, "DesktopB", "claude_cloud");
    let nowhere = nowhere.to_str().expect("utf8").to_owned();
    let run = |home: &Path, args: &[&str]| {
        let child = spawn_with(home, args, &[("PATH", &nowhere), ("USERPROFILE", &nowhere)]);
        Run::from(child.wait_with_output().expect("wait"))
    };
    let (a, b, exe) = (
        repo_a.to_str().expect("utf8"),
        repo_b.to_str().expect("utf8"),
        exe.to_str().expect("utf8"),
    );
    let roots = |home: &Path| -> Vec<String> {
        Home::at(home.to_path_buf())
            .load()
            .expect("load")
            .into_iter()
            .flat_map(|record| record.roots)
            .collect()
    };
    let folder = |binding: &str, dir: &str, verb: &str, apply: bool| {
        let mut args = vec![verb, "--binding", binding, "--dir", dir, "--mcp-exe", exe];
        if apply {
            args.push("--apply");
        }
        args.into_iter().map(str::to_owned).collect::<Vec<_>>()
    };
    let call = |home: &Path, args: Vec<String>| {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        run(home, &args)
    };

    // The preview shows scope, exe, binding and the exact command; it
    // changes nothing and holds no token.
    let shown = call(&b1, folder(&first.binding, a, "connect", false)).ok("preview");
    let preview = shown.json();
    assert_eq!(
        (&preview["status"], &preview["scope"], &preview["claude"]),
        (&json!("preview"), &json!("local"), &Value::Null)
    );
    assert_eq!(preview["binding_id"], first.binding.as_str());
    assert_eq!(
        preview["dir"],
        canonical_dir(&repo_a).expect("canonical").as_str()
    );
    let command: Vec<String> = serde_json::from_value(preview["command"].clone()).expect("array");
    assert_eq!(
        command[1..],
        [
            "mcp",
            "add",
            "--scope",
            "local",
            "--transport",
            "stdio",
            "rag-studio",
            "--",
            exe,
            "--binding",
            &first.binding
        ]
    );
    assert!(!shown.stdout.contains("rgd_"), "{}", shown.stdout);
    assert_eq!(preview["warnings"], json!([]));

    // A binding for an AI inside the LAN is not connected to Claude Code.
    let warned = call(&b0, folder(&inside.binding, a, "connect", false)).ok("internal preview");
    assert_eq!(warned.json()["warnings"].as_array().map(Vec::len), Some(1));
    let refused = call(&b0, folder(&inside.binding, a, "connect", true));
    assert_eq!(refused.code, 1, "{}", refused.stderr);
    assert!(
        refused.stderr.contains("claude_cloud"),
        "{}",
        refused.stderr
    );
    assert!(roots(&b0).is_empty());
    assert!(roots(&b1).is_empty());

    // --apply without the CLI approves the folder and shows the command.
    let applied = call(&b1, folder(&first.binding, a, "connect", true)).ok("apply a");
    assert_eq!(applied.json()["status"], "folder_approved");
    let line = applied.json()["command_line"]
        .as_str()
        .expect("line")
        .to_owned();
    assert!(
        line.contains("mcp add --scope local --transport stdio rag-studio --"),
        "{line}"
    );
    call(&b1, folder(&first.binding, b, "connect", true)).ok("apply b");
    let again = call(&b1, folder(&first.binding, a, "connect", true)).ok("apply a again");
    assert_eq!(again.json()["root_added"], false);
    let both = vec![
        canonical_dir(&repo_a).expect("a"),
        canonical_dir(&repo_b).expect("b"),
    ];
    assert_eq!(roots(&b1), both);
    assert!(
        files(&repo_a).is_empty() && files(&repo_b).is_empty(),
        "written into a repo"
    );
    let unknown = call(&b1, folder(&second.binding, a, "connect", true));
    assert_eq!(unknown.code, EXIT_PAIR_AGAIN, "{}", unknown.stderr);

    // One folder of two: released, the binding stays active.
    let one = call(&b1, folder(&first.binding, a, "disconnect", false)).ok("disconnect a");
    assert_eq!(one.json()["entry"]["result"], "manual");
    assert_eq!(
        (&one.json()["binding"], &one.json()["folders_left"]),
        (&json!("kept"), &json!(1))
    );
    assert_eq!(binding_status(&t.reader_b, &first.binding), "active");
    bridge(&b1, &["status"], "").ok("still reads");

    // The last folder while the Hub is away: released, binding kept to retry.
    t.lab.stop();
    let away = call(&b1, folder(&first.binding, b, "disconnect", false));
    assert_eq!(away.code, EXIT_NETWORK, "{}", away.stderr);
    assert!(
        away.stderr.contains("run disconnect again"),
        "{}",
        away.stderr
    );
    assert!(roots(&b1).is_empty());
    assert_eq!(Home::at(b1.clone()).load().expect("load").len(), 1);
    t.lab.restart();
    t.lab.clock(T0);
    let reader_b = t.lab.signed_in("readerb");

    // Again with the Hub back: revoked with its own credential, forgotten.
    let done = call(&b1, folder(&first.binding, b, "disconnect", false)).ok("disconnect b");
    assert_eq!(
        (&done.json()["hub"], &done.json()["binding"]),
        (&json!("revoked"), &json!("forgotten"))
    );
    assert_eq!(binding_status(&reader_b, &first.binding), "revoked");
    assert!(files_containing(&b1, first.binding.as_bytes()).is_empty());
    let gone = bridge(&b1, &["status", "--binding", &first.binding], "");
    assert_eq!(gone.code, EXIT_PAIR_AGAIN, "{}", gone.stderr);
    // The other device of the same person is untouched.
    bridge(&b2, &["status"], "").ok("other device");
    assert_eq!(binding_status(&reader_b, &second.binding), "active");

    // Already revoked on the Web page: disconnect still finishes.
    call(&b2, folder(&second.binding, a, "connect", true)).ok("connect b2");
    let revoked = reader_b.request(
        "POST",
        &format!("/api/v1/bindings/{}/revoke", second.binding),
        None,
    );
    assert!(revoked.status < 300, "{}", revoked.body);
    let after = call(&b2, folder(&second.binding, a, "disconnect", false)).ok("disconnect b2");
    assert_eq!(after.json()["hub"], "already_unusable (credential_revoked)");
    assert_eq!(after.json()["binding"], "forgotten");
}
