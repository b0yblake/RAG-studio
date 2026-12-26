//! L10 on loopback: what the desktop app does on machine A, without its
//! window, against an in-process Hub over HTTPS and the real `rag-mcp.exe`
//! (the reason this test lives in this package). Machine B has no desktop
//! app: it pairs with the bridge library, as `rag-bridge` does.
//!
//! Lab accounts, a lab CA and a stand-in for the Claude Code CLI that keeps
//! its entries in memory. The window, the tray and closing the app are
//! checked by `scripts/smoke-desktop.ps1`; two real machines and the real
//! Claude Code have their own acceptance.
#![cfg(windows)]

#[path = "../../hub/tests/common/mod.rs"]
mod common;
#[path = "../../hub/tests/common/idp.rs"]
mod idp;
#[path = "../../hub/tests/common/mcp_lab.rs"]
mod mcp_lab;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::Browser;
use mcp_lab::{Lab, Setup, ok, team};
use rag_bridge::connect::{ClaudeCli, DEFAULT_NAME, Ran};
use rag_bridge::hub::{self, PairProgress, PairRequest};
use rag_bridge::store::{BindingRecord, Home, Purpose, canonical_dir};
use rag_desktop_core::open::Opener;
use rag_desktop_core::pairing::PairState;
use rag_desktop_core::settings::SettingsStore;
use rag_desktop_core::verify::{self, TOOLS};
use rag_desktop_core::{ChatGptState, Desktop, HubHealth, Tools};
use serde_json::{Value, json};

// ------------------------------------------------------------ stand-ins ----

type Entries = Arc<Mutex<BTreeMap<(String, String), (String, Vec<String>)>>>;

/// `claude mcp get|add|remove` with local-scope entries per folder.
struct FakeClaude(Entries);

impl ClaudeCli for FakeClaude {
    fn path(&self) -> &Path {
        Path::new("claude.exe")
    }

    fn run(&self, args: &[String], cwd: &Path) -> Result<Ran, String> {
        let mut entries = self.0.lock().expect("entries");
        let dir = cwd.to_string_lossy().into_owned();
        let ran = |code, stdout: String| Ran {
            code: Some(code),
            stdout,
            stderr: String::new(),
        };
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        Ok(match args.as_slice() {
            ["mcp", "get", name] => match entries.get(&(dir, (*name).to_owned())) {
                Some((command, args)) => ran(
                    0,
                    format!("  Command: {command}\n  Args: {}\n", args.join(" ")),
                ),
                None => ran(1, String::new()),
            },
            [
                "mcp",
                "add",
                "--scope",
                "local",
                "--transport",
                "stdio",
                name,
                "--",
                command,
                rest @ ..,
            ] => {
                entries.insert(
                    (dir, (*name).to_owned()),
                    (
                        (*command).to_owned(),
                        rest.iter().map(|a| (*a).to_owned()).collect(),
                    ),
                );
                ran(0, String::new())
            }
            ["mcp", "remove", "--scope", "local", name] => {
                let found = entries.remove(&(dir, (*name).to_owned())).is_some();
                ran(i32::from(!found), String::new())
            }
            other => return Err(format!("unexpected call {other:?}")),
        })
    }
}

struct NoBrowser;

impl Opener for NoBrowser {
    fn open(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

/// Machine A: the app's folders, and what its Claude Code has registered.
struct Machine {
    dir: tempfile::TempDir,
    desktop: Desktop,
    entries: Entries,
}

impl Machine {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("machine");
        let entries = Entries::default();
        let shared = Arc::clone(&entries);
        let desktop = Desktop::new(
            SettingsStore::at(dir.path().join("desktop")),
            Home::at(dir.path().join("bridge")),
            Tools {
                claude: Box::new(move || Some(Box::new(FakeClaude(Arc::clone(&shared))))),
                mcp_exe: PathBuf::from(env!("CARGO_BIN_EXE_rag-mcp")),
                opener: Box::new(NoBrowser),
            },
        );
        Self {
            dir,
            desktop,
            entries,
        }
    }

    fn folder(&self, name: &str) -> String {
        let dir = self.dir.path().join(name);
        std::fs::create_dir_all(&dir).expect("folder");
        dir.to_string_lossy().into_owned()
    }

    fn trust(&self, lab: &Lab) {
        let ca = lab.dir().join("ca.pem");
        self.desktop
            .trust_hub(&lab.url(), ca.to_str())
            .expect("trust");
    }

    /// Everything this machine keeps, except the lab's own folders.
    fn kept(&self) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut open = vec![
            self.dir.path().join("desktop"),
            self.dir.path().join("bridge"),
        ];
        while let Some(dir) = open.pop() {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    open.push(path);
                } else {
                    found.push(path);
                }
            }
        }
        found
    }
}

// -------------------------------------------------------------- pairing ----

fn issue(person: &Browser<'_>, project: &str, channel: &str, label: &str) -> (String, String) {
    let body = json!({ "project_id": project, "channel": channel, "device_label": label });
    let issued = ok(
        person.request("POST", "/api/v1/pairings", Some(&body.to_string())),
        201,
    )["pairing"]
        .clone();
    let text = |key: &str| issued[key].as_str().expect(key).to_owned();
    (text("id"), text("code"))
}

fn state(person: &Browser<'_>, pairing: &str) -> String {
    person
        .request("GET", &format!("/api/v1/pairings/{pairing}"), None)
        .json()["pairing"]["state"]
        .as_str()
        .expect("state")
        .to_owned()
}

fn confirm(person: &Browser<'_>, pairing: &str, project: &str) {
    let body = json!({ "project_id": project }).to_string();
    let path = format!("/api/v1/pairings/{pairing}/confirm");
    ok(person.request("POST", &path, Some(&body)), 201);
}

fn until<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(started.elapsed() < Duration::from_secs(30), "never: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The person types the code in the app and confirms the device on the Web.
fn pair(machine: &Machine, lab: &Lab, person: &Browser<'_>, project: &str) -> String {
    let (id, code) = issue(person, project, "claude_cloud", "Laptop A");
    let app = &machine.desktop;
    app.start_pairing(&lab.url(), project, "A-PC", &code)
        .expect("start");
    until("waiting", || {
        matches!(app.pair_state(), PairState::Waiting { .. }).then_some(())
    });
    confirm(person, &id, project);
    let binding = until("paired", || match app.pair_state() {
        PairState::Done { binding_id } => Some(binding_id),
        PairState::Failed { problem } => panic!("{problem:?}"),
        _ => None,
    });
    app.cancel_pairing();
    binding
}

struct Quiet;

impl PairProgress for Quiet {
    fn claimed(&mut self, _: &str, _: &str) {}
}

/// Machine B without the app: the bridge library and an approved folder.
fn pair_b(lab: &Lab, person: &Browser<'_>, home: &Path, project: &str, dir: &str) -> String {
    let (id, code) = issue(person, project, "claude_cloud", "Laptop B");
    let (hub, project_id, at) = (lab.url(), project.to_owned(), home.to_path_buf());
    let ca = lab.dir().join("ca.pem");
    let device = std::thread::spawn(move || {
        hub::pair(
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
    until("claimed", || {
        (state(person, &id) == "claimed").then_some(())
    });
    confirm(person, &id, project);
    let record = device.join().expect("thread").expect("paired");
    let root = canonical(dir);
    Home::at(home.to_path_buf())
        .update(&record.binding_id, |r| r.roots.push(root))
        .expect("update")
        .expect("stored");
    record.binding_id
}

fn binding_status(person: &Browser<'_>, id: &str) -> String {
    ok(person.request("GET", "/api/v1/bindings", None), 200)["bindings"]
        .as_array()
        .expect("bindings")
        .iter()
        .find(|b| b["id"] == id)
        .map(|b| b["status"].as_str().expect("status").to_owned())
        .expect("binding")
}

/// The real path of a folder, as the bridge stores it.
fn canonical(dir: &str) -> String {
    canonical_dir(Path::new(dir)).expect("folder")
}

fn setup() -> Setup<'static> {
    Setup {
        timing: Default::default(),
        other_ca: false,
        prepare: None,
    }
}

// ---------------------------------------------------------------- tests ----

#[test]
fn a_hub_is_trusted_only_when_its_certificate_can_be_checked() {
    let mut lab = Lab::new(setup());
    let machine = Machine::new();
    let app = &machine.desktop;
    let offline = |health: HubHealth| match health {
        HubHealth::Offline { problem } => problem.code,
        HubHealth::Online { .. } => panic!("online"),
    };

    // Windows does not know the lab CA, and an unrelated one does not help.
    let wrong = machine.dir.path().join("wrong.pem");
    std::fs::write(&wrong, common::pki::LabCa::new("Another CA").pem()).expect("pem");
    for ca in [None, wrong.to_str()] {
        let seen = app.check_hub(&lab.url(), ca).expect("looked");
        assert_eq!(offline(seen.health), "tls_failed");
        assert_eq!(
            app.trust_hub(&lab.url(), ca).expect_err("refused").code,
            "tls_failed"
        );
    }
    assert!(app.overview().expect("o").hubs.is_empty());
    let copies = machine.dir.path().join("desktop").join("ca");
    // The right CA with a private key next to it is not a file to copy.
    let with_key = machine.dir.path().join("with-key.pem");
    let key = "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n";
    std::fs::write(&with_key, format!("{}\n{key}", lab.ca_pem)).expect("pem");
    assert_eq!(
        app.trust_hub(&lab.url(), with_key.to_str())
            .expect_err("key")
            .code,
        "bad_ca_file"
    );
    let left = std::fs::read_dir(&copies).map_or(0, Iterator::count);
    assert_eq!(left, 0, "a refused CA file is not kept");

    // The right one, chosen from a downloads folder that is emptied later.
    let downloaded = machine.dir.path().join("downloaded.pem");
    std::fs::write(&downloaded, &lab.ca_pem).expect("pem");
    let seen = app
        .trust_hub(&format!("{}/", lab.url()), downloaded.to_str())
        .expect("trust");
    assert_eq!(seen.url, lab.url());
    assert_eq!(seen.fingerprints.len(), 1);
    assert_eq!(seen.fingerprints[0].len(), 32 * 3 - 1);
    std::fs::remove_file(&downloaded).expect("remove");
    let HubHealth::Online { build, readiness } = app.hub_health(&lab.url()).expect("health") else {
        panic!("offline");
    };
    assert_eq!(build["product"], "RAG Studio Hub");
    assert_eq!(readiness["status"], "ready");

    // MCP over HTTPS is on in this lab; the app says so and nothing more.
    let project = "0b9c7c43-3f37-4a57-9a6b-0d3c3f1c2a11";
    let state = app.chatgpt_state(&lab.url(), project).expect("state");
    let ChatGptState::On { resource } = state else {
        panic!("{state:?}");
    };
    assert_eq!(resource, lab.mcp_url(project));

    // A stopped Hub is offline, not an old answer.
    if let Some(hub) = lab.hub.take() {
        lab.rt.block_on(hub.shutdown()).expect("shutdown");
    }
    assert_eq!(
        offline(app.hub_health(&lab.url()).expect("health")),
        "hub_unreachable"
    );
}

#[test]
fn two_machines_share_a_project_and_same_named_folders_keep_theirs() {
    let lab = Lab::new(setup());
    let team = team(&lab);
    // Reader B reads both projects, which carry the same name.
    let member = json!({ "login": "readerb", "role": "reader" }).to_string();
    let at = format!("/api/v1/projects/{}/members", team.p2);
    ok(team.admin2.request("POST", &at, Some(&member)), 201);

    let machine = Machine::new();
    machine.trust(&lab);
    let app = &machine.desktop;
    let one = pair(&machine, &lab, &team.reader_b, &team.p1);
    let two = pair(&machine, &lab, &team.reader_b, &team.p2);

    // Two clones called "app" on machine A, one more on machine B.
    let (work, home) = (machine.folder("work/app"), machine.folder("home/app"));
    // A file nobody else may open: connecting must not need it.
    let private = Path::new(&work).join("private.txt");
    std::fs::write(&private, b"not for the Hub").expect("file");
    let held = {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&private)
            .expect("hold")
    };
    let documents = |project: &str| {
        lab.count(
            "SELECT count(*) FROM documents WHERE project_id = ?1",
            project,
        )
    };
    let before = (documents(&team.p1), documents(&team.p2));
    for (binding, dir, project) in [(&one, &work, &team.p1), (&two, &home, &team.p2)] {
        let shown = app.preview(binding, dir, DEFAULT_NAME).expect("preview");
        assert_eq!(shown["project_id"], json!(project));
        assert_eq!(shown["scope"], "local");
        assert!(machine.entries.lock().expect("e").len() < 2, "only shown");
        let done = app.connect(binding, dir, DEFAULT_NAME).expect("connect");
        assert_eq!(done["status"], "connected");
        assert_eq!(done["verified"], true);
    }
    drop(held);
    assert_eq!(before, (documents(&team.p1), documents(&team.p2)));
    for (dir, files) in [(&work, 1), (&home, 0)] {
        assert_eq!(std::fs::read_dir(dir).expect("dir").count(), files);
    }

    let b_dir = tempfile::tempdir().expect("b");
    let b_app = b_dir.path().join("work/app");
    std::fs::create_dir_all(&b_app).expect("mkdir");
    let b_app = b_app.to_string_lossy().into_owned();
    let b_home = b_dir.path().join("bridge");
    let b = pair_b(&lab, &team.reader_b, &b_home, &team.p1, &b_app);

    // Same folder name, right project each time; same project from B.
    let overview = app.overview().expect("overview");
    assert_eq!(overview.bindings.len(), 2);
    for (binding, project) in [(&one, &team.p1), (&two, &team.p2)] {
        let shown = overview
            .bindings
            .iter()
            .find(|v| &v.binding_id == binding)
            .expect("shown");
        assert_eq!(&shown.project_id, project);
        assert_eq!(shown.project_name.as_deref(), Some("Payments"));
        assert_eq!(shown.folders.len(), 1);
        let seen = app
            .verify(binding, &shown.folders[0].dir)
            .expect("verified");
        assert_eq!((&seen.project_id, seen.documents), (project, 1));
        assert_eq!(seen.tools, TOOLS);
        assert_eq!(seen.channel, "claude_cloud");
        let status = app.project_status(binding).expect("status");
        assert_eq!(status["project_id"], json!(project));
    }
    let b_record = Home::at(b_home.clone()).load().expect("load").remove(0);
    let from_b = |record: &BindingRecord, dir: &str| {
        verify::verify(
            Path::new(env!("CARGO_BIN_EXE_rag-mcp")),
            &b_home,
            record,
            dir,
            verify::DEADLINE,
        )
    };
    let seen = from_b(&b_record, &canonical(&b_app)).expect("b");
    assert_eq!((&seen.project_id, seen.documents), (&team.p1, 1));
    // An answer for another project than the one shown is no success.
    let mut expects_p2 = b_record.clone();
    expects_p2.project_id.clone_from(&team.p2);
    let wrong = from_b(&expects_p2, &canonical(&b_app)).expect_err("wrong");
    assert_eq!(wrong.code, "wrong_project");

    // A folder approved for one binding is not served through the other.
    let crossed = app.verify(&two, &canonical(&work)).expect_err("crossed");
    assert_eq!(crossed.code, "folder_not_approved");
    assert_eq!(
        app.connect(&one, &work, "another-name")
            .expect_err("twice")
            .code,
        "folder_connected"
    );

    // Machine A keeps its settings, bindings and one CA copy; no document.
    for file in machine.kept() {
        let bytes = std::fs::read(&file).expect("read");
        for text in ["ALPHA731", "BRAVO942", "rgd_a_", "rgd_r_"] {
            assert!(
                !bytes.windows(text.len()).any(|w| w == text.as_bytes()),
                "{} holds {text}",
                file.display()
            );
        }
        assert!(bytes.len() < 64 * 1024, "{}", file.display());
    }

    // Ending A's connection leaves its other one and B alone.
    let ended = app.revoke(&one).expect("revoke");
    assert_eq!(ended["hub"], "revoked");
    assert_eq!(ended["folders"][0]["entry"]["result"], "removed");
    assert_eq!(binding_status(&team.reader_b, &one), "revoked");
    assert_eq!(
        app.verify(&one, &work).expect_err("gone").code,
        "pair_again"
    );
    assert!(app.verify(&two, &canonical(&home)).is_ok());
    assert!(from_b(&b_record, &canonical(&b_app)).is_ok());
    assert_eq!(binding_status(&team.reader_b, &b), "active");
    assert_eq!(machine.entries.lock().expect("e").len(), 1);

    // The last folder of a binding ends it too; then the Hub can go.
    let status: Value = app.disconnect(&two, &canonical(&home)).expect("disconnect");
    assert_eq!(status["binding"], "forgotten");
    assert_eq!(binding_status(&team.reader_b, &two), "revoked");
    app.forget_hub(&lab.url()).expect("forget");
    let kept: Vec<_> = machine
        .kept()
        .into_iter()
        .filter(|f| f.extension().is_some_and(|e| e == "pem" || e == "dpapi"))
        .collect();
    assert!(kept.is_empty(), "{kept:?}");
}

#[test]
fn a_code_for_another_channel_or_a_cancelled_wait_leaves_no_credential() {
    let lab = Lab::new(setup());
    let team = team(&lab);
    let machine = Machine::new();
    machine.trust(&lab);
    let app = &machine.desktop;
    let start = |code: &str| app.start_pairing(&lab.url(), &team.p1, "A-PC", code);

    let (id, code) = issue(&team.reader_b, &team.p1, "internal", "Laptop A");
    start(&code).expect("start");
    let problem = until("refused", || match app.pair_state() {
        PairState::Failed { problem } => Some(problem),
        PairState::Done { .. } => panic!("paired"),
        _ => None,
    });
    assert_eq!(problem.code, "channel_mismatch");
    // Even confirmed by mistake, the app never asks for the credential.
    confirm(&team.reader_b, &id, &team.p1);
    std::thread::sleep(Duration::from_millis(500));
    assert_ne!(state(&team.reader_b, &id), "completed");

    let (id, code) = issue(&team.reader_b, &team.p1, "claude_cloud", "Laptop A");
    start(&code).expect("start");
    until("waiting", || {
        matches!(app.pair_state(), PairState::Waiting { .. }).then_some(())
    });
    assert_eq!(
        start(&code).expect_err("one at a time").code,
        "pairing_in_progress"
    );
    app.cancel_pairing();
    assert_eq!(app.pair_state(), PairState::Idle);
    confirm(&team.reader_b, &id, &team.p1);
    // Longer than one waiting step of the bridge.
    std::thread::sleep(Duration::from_secs(4));
    assert_ne!(state(&team.reader_b, &id), "completed");
    assert_eq!(app.pair_state(), PairState::Idle);

    // A code that is not the Hub's is the Hub's refusal, not a hang.
    start("AAAAA-AAAAA").expect("start");
    let problem = until("refused", || match app.pair_state() {
        PairState::Failed { problem } => Some(problem),
        _ => None,
    });
    assert!(
        !problem.code.is_empty() && problem.code != "local",
        "{problem:?}"
    );
    assert!(app.overview().expect("o").bindings.is_empty());
    assert!(
        !machine
            .kept()
            .iter()
            .any(|f| f.extension().is_some_and(|e| e == "dpapi"))
    );
}
