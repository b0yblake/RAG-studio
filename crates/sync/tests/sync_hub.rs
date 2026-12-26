//! L11-T01 and L11-T02 end to end on loopback: a temporary folder on one or
//! two "machines", the uploading credential paired as a person would, and an
//! in-process Hub (`dev` profile) with an embedder that records its inputs.
//!
//! Checked: nothing is sent before a person agreed, what is excluded is in
//! no file of the Hub, no log line and no model input, a hundred saves,
//! renames and lost events, a Hub that is away, two machines changing the
//! same file, another branch, and an ended connection that stays ended.
//! Lab accounts and fixture text only.
#![cfg(windows)]

#[path = "../../../apps/hub/tests/common/mod.rs"]
mod common;
#[path = "../../../apps/hub/tests/common/embed.rs"]
mod embed;
#[path = "common/tree.rs"]
mod tree;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use common::Browser;
use embed::{Fake, Lab, Team, fake_preview, publish, team};
use rag_bridge::hub::{PairProgress, PairRequest};
use rag_bridge::store::Purpose;
use rag_hub::runtime::NetProfile;
use rag_hub::{Hub, HubConfig};
use rag_sync::engine::{Agreement, FileView, Phase, Side, SourceView, UplinkView};
use rag_sync::plan::{Choice, State};
use rag_sync::{Preview, SourceKind, Syncer, Timing};
use serde_json::{Value, json};
use tree::{LEFT_OUT, Tree, write};

const PAYMENT: &str = "docs/rag/payment.md";
const REFUND: &str = "docs/rag/quy định/hoàn tiền.md";

// ----------------------------------------------------------------- logs ----

/// Everything the Hub logs in this test program, at the most talkative
/// level. The folder watcher is left out: it runs on the person's machine,
/// where the names of their files are no secret.
static LOG: Mutex<Vec<u8>> = Mutex::new(Vec::new());

struct ToLog;

impl Write for ToLog {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        LOG.lock().expect("log").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn keep_log() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        tracing_subscriber::fmt()
            .with_env_filter("trace,notify=off")
            .with_ansi(false)
            .with_writer(|| ToLog)
            .init();
    });
}

// ------------------------------------------------------------------ lab ----

fn quick() -> Timing {
    Timing {
        quiet: Duration::from_millis(150),
        longest: Duration::from_millis(1500),
        regular: Duration::from_secs(600),
        retry: (Duration::from_millis(200), Duration::from_millis(500)),
        settle: Duration::from_millis(400),
        listen: true,
    }
}

/// The person confirms the device on the Web as soon as it asks.
struct Confirms<'a> {
    person: &'a Browser<'static>,
    pairing: String,
    project: &'a str,
}

impl PairProgress for Confirms<'_> {
    fn claimed(&mut self, _: &str, _: &str) {
        let path = format!("/api/v1/pairings/{}/confirm", self.pairing);
        let body = json!({ "project_id": self.project }).to_string();
        let reply = self.person.request("POST", &path, Some(&body));
        assert_eq!(reply.status, 201, "{}", reply.body);
    }
}

fn pair(
    lab: &Lab,
    home: &rag_bridge::store::Home,
    person: &Browser<'static>,
    project: &str,
    purpose: Purpose,
) -> String {
    let body = json!({
        "project_id": project, "channel": "internal", "device_label": "Laptop A",
        "purpose": purpose.as_str(),
    });
    let issued = person.request("POST", "/api/v1/pairings", Some(&body.to_string()));
    assert_eq!(issued.status, 201, "{}", issued.body);
    let pairing = issued.json()["pairing"].clone();
    let text = |key: &str| pairing[key].as_str().expect(key).to_owned();
    let request = PairRequest {
        hub: &format!("http://{}", lab.addr),
        project_id: project,
        device_name: "A-PC",
        ca_file: None,
        resolve: None,
        code: &text("code"),
        channel: Some("internal"),
        purpose,
    };
    let mut confirms = Confirms {
        person,
        pairing: text("id"),
        project,
    };
    rag_bridge::hub::pair(home, &request, &mut confirms, Duration::from_secs(20))
        .expect("pair")
        .binding_id
}

/// One machine of one person: its own state, credential and program.
struct Machine {
    dir: tempfile::TempDir,
    syncer: Option<Syncer>,
    binding: String,
}

impl Machine {
    fn new(lab: &Lab, person: &Browser<'static>, project: &str) -> Self {
        let dir = tempfile::tempdir().expect("tmp");
        let mut machine = Self {
            syncer: None,
            binding: String::new(),
            dir,
        };
        machine.start(quick());
        machine.binding = pair(lab, machine.syncer().home(), person, project, Purpose::Sync);
        machine
    }

    fn state_dir(&self) -> PathBuf {
        self.dir.path().join("sync")
    }

    fn start(&mut self, timing: Timing) {
        self.syncer = None;
        self.syncer = Some(Syncer::open(self.state_dir(), timing).expect("open"));
    }

    fn syncer(&self) -> &Syncer {
        self.syncer.as_ref().expect("running")
    }

    /// Agrees to `files` of the `docs/rag` folder of `root`.
    fn agree(&self, root: &Path, files: &[&str]) -> String {
        let preview = Preview::of(SourceKind::Docs, root, None).expect("preview");
        self.syncer()
            .add_source(
                &self.binding,
                SourceKind::Docs,
                root,
                None,
                &agreement(&preview, files),
            )
            .expect("source")
    }

    fn uplinks(&self) -> Vec<UplinkView> {
        self.syncer().overview().expect("overview")
    }

    fn source(&self) -> SourceView {
        self.uplinks()[0].sources[0].clone()
    }

    fn file(&self, rel: &str) -> FileView {
        let source = self.source();
        let found = source.files.iter().find(|file| file.rel == rel);
        found.unwrap_or_else(|| panic!("no {rel}")).clone()
    }

    fn until(&self, rel: &str, state: State) -> FileView {
        until(&format!("{rel} is {state:?}"), || {
            let file = self.file(rel);
            (file.state == state)
                .then_some(file)
                .ok_or_else(|| format!("{:?}", self.source()))
        })
    }

    fn until_phase(&self, wanted: impl Fn(&Phase) -> bool) -> SourceView {
        until("phase", || {
            let source = self.source();
            if wanted(&source.phase) {
                Ok(source)
            } else {
                Err(format!("{:?}", source.phase))
            }
        })
    }
}

fn agreement(preview: &Preview, files: &[&str]) -> Agreement {
    Agreement {
        branch: preview.branch.clone(),
        files: files.iter().map(|rel| (*rel).to_owned()).collect(),
        instructions_read: true,
    }
}

fn until<T>(what: &str, look: impl Fn() -> Result<T, String>) -> T {
    let started = Instant::now();
    loop {
        match look() {
            Ok(found) => return found,
            Err(now) => assert!(
                started.elapsed() < Duration::from_secs(40),
                "never: {what}; now {now}"
            ),
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn lab() -> (Lab, Team) {
    keep_log();
    let lab = Lab::new(&fake_preview("sync-lab", 8));
    let team = team(&lab);
    (lab, team)
}

fn rows(lab: &Lab, sql: &'static str) -> i64 {
    lab.count(sql, String::new())
}

const DOCUMENTS: &str = "SELECT count(*) FROM documents WHERE ?1 = ''";
const DRAFTS: &str = "SELECT count(*) FROM drafts WHERE ?1 = ''";
const REVISIONS: &str = "SELECT count(*) FROM revisions WHERE ?1 = ''";
const UPLOADS: &str =
    "SELECT count(*) FROM audit WHERE ?1 = '' AND action = 'sync.upload' AND result = 'ok'";

/// The person's draft of a document, as the Web shows it.
fn web_draft(who: &Browser<'_>, project: &str, path: &str) -> Value {
    let list = who.request(
        "GET",
        &format!("/api/v1/projects/{project}/documents"),
        None,
    );
    let list = list.json();
    let found = list["documents"]
        .as_array()
        .expect("documents")
        .iter()
        .find(|document| document["path"] == path || document["document"]["path"] == path);
    let found = found.unwrap_or_else(|| panic!("no {path} in {list}"));
    let id = found["my_draft"]["draft"]["id"]
        .as_str()
        .expect("draft")
        .to_owned();
    let reply = who.request(
        "GET",
        &format!("/api/v1/projects/{project}/drafts/{id}"),
        None,
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply.json()
}

fn stop_hub(lab: &mut Lab) {
    let hub = lab.hub.take().expect("hub");
    lab.rt.block_on(hub.shutdown()).expect("shutdown");
}

/// Starts the Hub again where the machines expect it.
fn start_hub(lab: &mut Lab) {
    let started = Instant::now();
    let hub = loop {
        let config = HubConfig {
            data_root: lab.root.clone(),
            bind: lab.addr,
            web_dir: None,
            net: NetProfile::Dev,
        };
        match lab.rt.block_on(Hub::start(config)) {
            Ok(hub) => break hub,
            Err(error) => {
                assert!(started.elapsed() < Duration::from_secs(10), "hub: {error}");
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    };
    lab.hub = Some(hub);
    assert_eq!(common::wait_until_settled(lab.addr).0, 200);
}

/// Every file below `dir`; those another program keeps to itself are
/// skipped.
fn bytes_below(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut all = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).expect("read_dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                folders.push(path);
            } else if let Ok(bytes) = std::fs::read(&path) {
                all.push((path, bytes));
            }
        }
    }
    all
}

fn holds(bytes: &[u8], text: &str) -> bool {
    let (bytes, text) = (bytes.to_ascii_lowercase(), text.to_ascii_lowercase());
    bytes
        .windows(text.len())
        .any(|window| window == text.as_bytes())
}

fn git(root: &Path, args: &[&str]) {
    let done = std::process::Command::new("git")
        .arg("-C")
        .arg(rag_sync::disk::shown(root))
        .args([
            "-c",
            "user.name=lab",
            "-c",
            "user.email=lab@example.invalid",
        ])
        .args(["-c", "core.autocrlf=false", "-c", "commit.gpgsign=false"])
        .args(["-c", "core.hooksPath=none"])
        .args(args)
        .output()
        .expect("git");
    assert!(
        done.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&done.stderr)
    );
}

// ---------------------------------------------------------------- tests ----

#[test]
fn what_is_excluded_or_not_agreed_to_never_reaches_the_hub() {
    let (lab, team) = lab();
    let fake = Fake::new(&fake_preview("sync-lab", 8));
    lab.install(&fake);
    let tree = Tree::new().with_everything_left_out();
    let machine = Machine::new(&lab, &team.editor, &team.p1);
    let syncer = machine.syncer();

    // An AI client of the same person on the same machine is no source.
    let ai_home = rag_bridge::store::Home::at(machine.dir.path().join("bridge"));
    let ai = pair(&lab, &ai_home, &team.editor, &team.p1, Purpose::Read);
    assert_eq!(machine.uplinks().len(), 1, "only the uploading connection");
    assert!(machine.uplinks()[0].sources.is_empty());

    let preview = Preview::of(SourceKind::Docs, &tree.root(), None).expect("preview");
    assert_eq!(preview.files.len(), 2);
    let refuse = |binding: &str, files: &[&str], read: bool| {
        let agreement = Agreement {
            instructions_read: read,
            ..agreement(&preview, files)
        };
        syncer
            .add_source(binding, SourceKind::Docs, &tree.root(), None, &agreement)
            .expect_err("refused")
            .code
    };
    assert_eq!(
        refuse(&machine.binding, &[PAYMENT], false),
        "instructions_unread"
    );
    assert_eq!(refuse(&machine.binding, &[], true), "nothing_chosen");
    assert_eq!(refuse(&ai, &[PAYMENT], true), "pair_again");
    for (rel, _) in LEFT_OUT {
        assert_eq!(
            refuse(&machine.binding, &[PAYMENT, rel], true),
            "file_not_offered"
        );
    }
    // Looking and refusing sent nothing.
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!((rows(&lab, DOCUMENTS), rows(&lab, UPLOADS)), (0, 0));

    // One of the two files is agreed to.
    machine.agree(&tree.root(), &[PAYMENT]);
    let file = machine.until(PAYMENT, State::Drafted);
    assert_eq!(
        (file.changed_here, file.draft, file.published),
        (false, Side::Same, Side::Absent),
        "a draft, and nobody else reads it"
    );
    let source = machine.source();
    let new: Vec<&str> = source
        .new_files
        .iter()
        .map(|file| file.rel.as_str())
        .collect();
    assert_eq!(new, [REFUND], "offered, not sent");
    assert_eq!(rows(&lab, DOCUMENTS), 1);
    assert_eq!(rows(&lab, REVISIONS), 0, "never published by itself");

    // A person publishes; the text goes to search and to the model.
    let draft = web_draft(&team.editor, &team.p1, "payment.md");
    let document = file.document_id.expect("document");
    publish(
        &team.editor,
        &team.p1,
        &document,
        draft["draft"]["id"].as_str().expect("id"),
    );
    embed::settle(&team.op);
    machine.syncer().check_now(&source.id).expect("check");
    let file = machine.until(PAYMENT, State::Published);
    assert_eq!((file.draft, file.published), (Side::Absent, Side::Same));

    let seen = fake.seen().join("\n");
    assert!(seen.contains("ALPHA731"), "the model did read the document");
    let log = LOG.lock().expect("log").clone();
    assert!(
        holds(&log, "embedding batch stored"),
        "the log covers that work"
    );
    let stored = bytes_below(lab.root.path());
    assert!(
        stored.iter().any(|(path, bytes)| {
            path.extension()
                .is_some_and(|ext| ext.to_string_lossy().contains("wal"))
                && !bytes.is_empty()
        }),
        "the write-ahead log is among the files"
    );
    assert!(stored.iter().any(|(_, bytes)| holds(bytes, "ALPHA731")));
    let refund = "hoàn tiền";
    for mark in [tree::MARK, refund, "Hoàn trong 3 ngày"] {
        assert!(!holds(seen.as_bytes(), mark), "{mark} in a model input");
        let line = log.split(|b| *b == b'\n').find(|line| holds(line, mark));
        assert!(
            line.is_none(),
            "{mark} in the log: {:?}",
            line.map(String::from_utf8_lossy)
        );
        for (path, bytes) in &stored {
            assert!(!holds(bytes, mark), "{mark} in {}", path.display());
        }
    }
    // Nor did the folder's own place on the machine.
    let place = tree.root().to_string_lossy().into_owned();
    assert!(!holds(&log, &place));
    assert!(stored.iter().all(|(_, bytes)| !holds(bytes, &place)));

    // An approved file that gets a key stops being sent.
    write(
        &tree.file(PAYMENT),
        "# x\n-----BEGIN PRIVATE KEY-----\nMARKER-LATER\n",
    );
    let file = machine.until(PAYMENT, State::LeftOut);
    assert_eq!(file.why.as_deref(), Some("secret"));
    assert!(
        bytes_below(lab.root.path())
            .iter()
            .all(|(_, bytes)| !holds(bytes, tree::MARK))
    );
    assert_eq!(rows(&lab, UPLOADS), 1);
}

#[test]
fn a_hundred_saves_a_rename_and_a_deletion() {
    let (lab, team) = lab();
    let tree = Tree::new();
    let machine = Machine::new(&lab, &team.editor, &team.p1);
    machine.agree(&tree.root(), &[PAYMENT, REFUND]);
    machine.until(PAYMENT, State::Drafted);
    machine.until(REFUND, State::Drafted);
    let before = rows(&lab, UPLOADS);
    assert_eq!(before, 2);

    for save in 1..=100 {
        write(
            &tree.file(PAYMENT),
            &format!("# Đối soát\n\nLần lưu {save}.\n"),
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let last = "# Đối soát\n\nLần lưu 100.\n";
    until("the last save is the draft", || {
        let draft = web_draft(&team.editor, &team.p1, "payment.md");
        (draft["content"] == last)
            .then_some(())
            .ok_or_else(|| draft.to_string())
    });
    let sent = rows(&lab, UPLOADS) - before;
    assert!((1..=10).contains(&sent), "100 saves became {sent} uploads");
    assert_eq!(rows(&lab, DRAFTS), 2, "one draft per file, saved into");

    // Renamed: the old name is only missing, the new one waits for a yes.
    let renamed = "docs/rag/quy định/hoàn trả.md";
    std::fs::rename(tree.file(REFUND), tree.file(renamed)).expect("rename");
    let file = machine.until(REFUND, State::Missing);
    assert_eq!(file.draft, Side::Other, "still on the Hub");
    let source = until("the new name is offered", || {
        let source = machine.source();
        (!source.new_files.is_empty())
            .then_some(source)
            .ok_or_else(String::new)
    });
    assert_eq!(source.new_files[0].rel, renamed);
    assert_eq!(source.new_files[0].renamed_from.as_deref(), Some(REFUND));
    // Agreed to under its new name: a new document beside the old one, which
    // stays listed until a person withdraws it on the Web.
    let preview = machine
        .syncer()
        .preview_source(&source.id)
        .expect("preview");
    machine
        .syncer()
        .agree(&source.id, &agreement(&preview, &[PAYMENT, renamed]))
        .expect("agree");
    machine.until(renamed, State::Drafted);
    machine.until(REFUND, State::Missing);
    let sent = sent + 1;
    // Deleted: the same, nothing is withdrawn.
    std::fs::remove_file(tree.file(PAYMENT)).expect("rm");
    machine.until(PAYMENT, State::Missing);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(rows(&lab, DOCUMENTS), 3);
    assert_eq!(rows(&lab, UPLOADS), before + sent);
    const ACTIVE: &str = "SELECT count(*) FROM documents WHERE ?1 = '' AND state = 'active'";
    assert_eq!(rows(&lab, ACTIVE), 3);
    // It came back: goes on where it was.
    write(&tree.file(PAYMENT), "# Đối soát\n\nQuay lại.\n");
    machine.until(PAYMENT, State::Drafted);
    assert_eq!(rows(&lab, DRAFTS), 3);
}

#[test]
fn changes_without_any_event_are_found_by_the_regular_look_and_at_the_start() {
    let (lab, team) = lab();
    let tree = Tree::new();
    let mut machine = Machine::new(&lab, &team.editor, &team.p1);
    machine.agree(&tree.root(), &[PAYMENT]);
    machine.until(PAYMENT, State::Drafted);
    // Changed while the program was not running.
    machine.syncer = None;
    write(&tree.file(PAYMENT), "# Lúc tắt\n");
    machine.start(Timing {
        listen: false,
        regular: Duration::from_millis(700),
        ..quick()
    });
    let text = |wanted: &str| {
        until(wanted, || {
            let draft = web_draft(&team.editor, &team.p1, "payment.md");
            (draft["content"] == wanted)
                .then_some(())
                .ok_or_else(|| draft.to_string())
        });
    };
    text("# Lúc tắt\n");
    // Changed while nobody listened.
    write(&tree.file(PAYMENT), "# Không có sự kiện\n");
    text("# Không có sự kiện\n");
}

#[test]
fn a_hub_that_is_away_delays_and_an_ended_connection_never_sends_again() {
    let (mut lab, team) = lab();
    let tree = Tree::new();
    let mut machine = Machine::new(&lab, &team.editor, &team.p1);
    machine.agree(&tree.root(), &[PAYMENT]);
    machine.until(PAYMENT, State::Drafted);

    stop_hub(&mut lab);
    write(&tree.file(PAYMENT), "# Viết khi mất mạng\n");
    machine.until_phase(|phase| matches!(phase, Phase::Away { code } if code == "hub_unreachable"));
    let file = machine.file(PAYMENT);
    assert_eq!(
        file.state,
        State::Drafted,
        "what the Hub said last stays visible"
    );
    start_hub(&mut lab);
    until("the text arrived by itself", || {
        let draft = web_draft(&team.editor, &team.p1, "payment.md");
        (draft["content"] == "# Viết khi mất mạng\n")
            .then_some(())
            .ok_or_else(|| draft.to_string())
    });
    machine.until(PAYMENT, State::Drafted);
    let sent = rows(&lab, UPLOADS);

    // Ended while the Hub is away: it stops at once, here.
    stop_hub(&mut lab);
    write(&tree.file(PAYMENT), "# MARKER-SAU-KHI-GO\n");
    let revoked = machine
        .syncer()
        .disconnect(&machine.binding)
        .expect("ended");
    assert!(!revoked, "the Hub could not be told yet");
    assert_eq!(machine.source().phase, Phase::Stopped);
    let again = machine.syncer().add_source(
        &machine.binding,
        SourceKind::Docs,
        &tree.root(),
        None,
        &agreement(
            &Preview::of(SourceKind::Docs, &tree.root(), None).expect("preview"),
            &[REFUND],
        ),
    );
    assert_eq!(again.expect_err("ended").code, "pair_again");
    // Even after the program restarts and the Hub is back.
    machine.syncer = None;
    start_hub(&mut lab);
    const REVOKED: &str = "SELECT count(*) FROM bindings WHERE id = ?1 AND revoked_at IS NOT NULL";
    assert_eq!(lab.count(REVOKED, machine.binding.clone()), 0);
    machine.start(quick());
    write(&tree.file(PAYMENT), "# MARKER-SAU-KHI-GO 2\n");
    until("the credential is revoked at the Hub", || {
        let revoked = lab.count(REVOKED, machine.binding.clone());
        (revoked == 1)
            .then_some(())
            .ok_or_else(|| revoked.to_string())
    });
    until("the connection is forgotten here", || {
        let uplinks = machine.uplinks();
        uplinks
            .is_empty()
            .then_some(())
            .ok_or_else(|| format!("{uplinks:?}"))
    });
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(rows(&lab, UPLOADS), sent);
    assert!(
        bytes_below(lab.root.path())
            .iter()
            .all(|(_, bytes)| !holds(bytes, "MARKER-SAU"))
    );
    // Nothing is left to send with.
    let left = bytes_below(&machine.state_dir());
    assert!(
        left.iter()
            .all(|(path, _)| path.extension().is_none_or(|ext| ext != "dpapi"))
    );
}

#[test]
fn a_connection_revoked_on_the_web_or_an_editor_who_is_none_any_more_sends_nothing() {
    let (lab, team) = lab();
    let tree = Tree::new();
    let machine = Machine::new(&lab, &team.editor, &team.p1);
    machine.agree(&tree.root(), &[PAYMENT]);
    machine.until(PAYMENT, State::Drafted);
    let sent = rows(&lab, UPLOADS);

    // The role is asked at every request, not once at pairing.
    let members = format!("/api/v1/projects/{}/members", team.p1);
    let list = team.admin.request("GET", &members, None).json();
    let editor = list["members"]
        .as_array()
        .expect("members")
        .iter()
        .find(|member| member["login"] == "editora")
        .expect("editor")["user_id"]
        .as_str()
        .expect("id")
        .to_owned();
    let role = |role: &str| {
        let body = json!({ "role": role }).to_string();
        let reply = team
            .admin
            .request("PUT", &format!("{members}/{editor}"), Some(&body));
        assert!(
            matches!(reply.status, 200 | 204),
            "{} {}",
            reply.status,
            reply.body
        );
    };
    role("reader");
    write(&tree.file(PAYMENT), "# Không còn quyền\n");
    machine.until_phase(|phase| matches!(phase, Phase::Denied { .. }));
    assert_eq!(rows(&lab, UPLOADS), sent);
    role("editor");
    let source = machine.source().id;
    machine.syncer().check_now(&source).expect("check");
    until("editor again", || {
        let now = rows(&lab, UPLOADS);
        (now == sent + 1)
            .then_some(())
            .ok_or_else(|| now.to_string())
    });

    let revoke = team.editor.request(
        "POST",
        &format!("/api/v1/bindings/{}/revoke", machine.binding),
        Some("{}"),
    );
    assert!(
        matches!(revoke.status, 200 | 204),
        "{} {}",
        revoke.status,
        revoke.body
    );
    write(&tree.file(PAYMENT), "# Sau khi thu hồi\n");
    machine.until_phase(
        |phase| matches!(phase, Phase::Unpaired { code } if code == "credential_revoked"),
    );
    write(&tree.file(PAYMENT), "# Sau khi thu hồi 2\n");
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(rows(&lab, UPLOADS), sent + 1);
}

#[test]
fn two_machines_changing_the_same_file_never_overwrite_each_other() {
    let (lab, team) = lab();
    let (one, two) = (Tree::new(), Tree::new());
    let a = Machine::new(&lab, &team.editor, &team.p1);
    a.agree(&one.root(), &[PAYMENT]);
    a.until(PAYMENT, State::Drafted);
    // The same person's other machine has the same text: recognised.
    let b = Machine::new(&lab, &team.editor, &team.p1);
    b.agree(&two.root(), &[PAYMENT]);
    b.until(PAYMENT, State::Drafted);
    assert_eq!(rows(&lab, UPLOADS), 1);
    // A colleague's machine: the document is somebody else's draft.
    let three = Tree::new();
    let c = Machine::new(&lab, &team.admin, &team.p1);
    c.agree(&three.root(), &[PAYMENT]);
    let file = c.until(PAYMENT, State::Conflict);
    assert_eq!(file.why.as_deref(), Some("someone_elses_draft"));

    // A saves, then B saves something else.
    write(&one.file(PAYMENT), "# Bản của A\n");
    let content = || web_draft(&team.editor, &team.p1, "payment.md")["content"].clone();
    until("A's text", || {
        (content() == "# Bản của A\n")
            .then_some(())
            .ok_or_else(|| content().to_string())
    });
    write(&two.file(PAYMENT), "# Bản của B\n");
    let file = b.until(PAYMENT, State::Conflict);
    assert_eq!(file.why.as_deref(), Some("draft_changed"));
    assert_eq!((file.changed_here, file.draft), (true, Side::Other));
    assert_eq!(content(), "# Bản của A\n", "B did not write over A");

    // Published: A's text is what everybody reads.
    let draft = web_draft(&team.editor, &team.p1, "payment.md");
    let document = file.document_id.expect("document");
    publish(
        &team.editor,
        &team.p1,
        &document,
        draft["draft"]["id"].as_str().expect("id"),
    );
    let check = |machine: &Machine| {
        let id = machine.source().id;
        machine.syncer().check_now(&id).expect("check");
    };
    check(&a);
    a.until(PAYMENT, State::Published);
    check(&b);
    until("B is behind a new version", || {
        let file = b.file(PAYMENT);
        (file.why.as_deref() == Some("base_changed"))
            .then_some(())
            .ok_or_else(|| format!("{file:?}"))
    });
    // B's person decides: first leave the Hub as it is, then send after all.
    let source = b.source().id;
    b.syncer()
        .decide(&source, PAYMENT, Choice::KeepHub)
        .expect("keep");
    b.until(PAYMENT, State::KeptHub);
    let uploads = rows(&lab, UPLOADS);
    b.syncer()
        .decide(&source, PAYMENT, Choice::SendMine)
        .expect("send");
    let file = b.until(PAYMENT, State::Drafted);
    assert_eq!((file.draft, file.published), (Side::Same, Side::Other));
    assert_eq!(rows(&lab, UPLOADS), uploads + 1);
    assert_eq!(
        rows(&lab, REVISIONS),
        1,
        "still only what a person published"
    );
    assert_eq!(content(), "# Bản của B\n");
    let source = team.editor.request(
        "GET",
        &format!("/api/v1/projects/{}/documents/{document}/source", team.p1),
        None,
    );
    assert_eq!(
        source.body, "# Bản của A\n",
        "readers see what was published"
    );
}

#[test]
fn another_branch_is_not_sent_and_a_commit_marks_the_draft() {
    let (lab, team) = lab();
    let tree = Tree::new();
    // A real repository instead of the fixture's outline of one.
    std::fs::remove_dir_all(tree.file(".git")).expect("rm");
    git(&tree.root(), &["init", "-q", "-b", "main"]);
    git(&tree.root(), &["add", "docs"]);
    git(&tree.root(), &["commit", "-q", "-m", "one"]);
    let machine = Machine::new(&lab, &team.editor, &team.p1);
    std::thread::sleep(quick().settle);
    machine.agree(&tree.root(), &[PAYMENT]);
    machine.until(PAYMENT, State::Drafted);
    assert_eq!(machine.source().branch.as_deref(), Some("main"));
    let mark = || web_draft(&team.editor, &team.p1, "payment.md")["draft"]["git"].clone();
    let first = mark();
    assert_eq!(first["modified"], false);
    assert_eq!(first["commit"].as_str().map(str::len), Some(40));

    // Changed, not committed yet: the mark says so.
    write(&tree.file(PAYMENT), "# Nhánh chính\n");
    until("modified", || {
        (mark()["modified"] == true)
            .then_some(())
            .ok_or_else(|| mark().to_string())
    });
    // Committed: the same text gets the commit it is in.
    git(&tree.root(), &["commit", "-q", "-am", "two"]);
    until("committed", || {
        let now = mark();
        (now["modified"] == false && now["commit"] != first["commit"])
            .then_some(())
            .ok_or_else(|| now.to_string())
    });
    machine.until_phase(|phase| *phase == Phase::Watching);
    let sent = rows(&lab, UPLOADS);

    // Another branch with another text, and saves on it.
    git(&tree.root(), &["checkout", "-q", "-b", "thu-nghiem"]);
    write(&tree.file(PAYMENT), "# MARKER-NHANH-KHAC\n");
    machine.until_phase(|phase| {
        matches!(
            phase,
            Phase::Held {
                reason: "other_branch"
            }
        )
    });
    git(&tree.root(), &["commit", "-q", "-am", "MARKER-LOI-GHI"]);
    let source = machine.source().id;
    for _ in 0..5 {
        machine.syncer().check_now(&source).expect("check");
        std::thread::sleep(Duration::from_millis(200));
    }
    // Agreeing to more files needs a look at the branch it is about.
    let preview = machine.syncer().preview_source(&source).expect("preview");
    assert_eq!(preview.branch.as_deref(), Some("thu-nghiem"));
    let old = Agreement {
        branch: Some("main".into()),
        ..agreement(&preview, &[PAYMENT, REFUND])
    };
    assert_eq!(
        machine
            .syncer()
            .agree(&source, &old)
            .expect_err("not it")
            .code,
        "other_branch"
    );
    git(&tree.root(), &["checkout", "-q", "--detach"]);
    machine.syncer().check_now(&source).expect("check");
    machine.until_phase(|phase| {
        matches!(
            phase,
            Phase::Held {
                reason: "detached_head"
            }
        )
    });

    // Back and forth: only the agreed branch is ever read.
    for _ in 0..4 {
        git(&tree.root(), &["checkout", "-q", "main"]);
        git(&tree.root(), &["checkout", "-q", "thu-nghiem"]);
    }
    git(&tree.root(), &["checkout", "-q", "main"]);
    machine.until_phase(|phase| *phase == Phase::Watching);
    machine.until(PAYMENT, State::Drafted);
    assert_eq!(rows(&lab, UPLOADS), sent);
    for (path, bytes) in bytes_below(lab.root.path()) {
        for mark in ["MARKER-NHANH", "MARKER-LOI", "thu-nghiem"] {
            assert!(!holds(&bytes, mark), "{mark} in {}", path.display());
        }
    }
    // It goes on, on the branch it was agreed for.
    write(&tree.file(PAYMENT), "# Nhánh chính, sửa tiếp\n");
    until("sent", || {
        (rows(&lab, UPLOADS) > sent)
            .then_some(())
            .ok_or_else(String::new)
    });

    // Paused by the person: nothing, until they go on.
    machine.syncer().pause(&source, true).expect("pause");
    let sent = rows(&lab, UPLOADS);
    write(&tree.file(PAYMENT), "# Lúc tạm dừng\n");
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(rows(&lab, UPLOADS), sent);
    machine.syncer().pause(&source, false).expect("go on");
    until("sent", || {
        (rows(&lab, UPLOADS) > sent)
            .then_some(())
            .ok_or_else(String::new)
    });
}
