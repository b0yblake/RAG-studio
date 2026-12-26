//! The running synchronisation of one person's machine: which folders are
//! watched, when each is looked at, and how a connection ends.
//!
//! One thread does all the work, one source at a time. A change makes it
//! look at the source once things are quiet; besides that every source is
//! looked at when the program starts, after the machine slept, and every
//! few minutes, so that an event nobody received is made up for.
//!
//! Stopping comes first and lasts: it is on disk before anything else
//! happens, survives a restart, and needs no Hub. The credential is revoked
//! at the Hub when it can be reached.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use rag_bridge::hub::{EXIT_PAIR_AGAIN, Session};
use rag_bridge::store::{BindingRecord, Home, Purpose};
use serde::Serialize;

use crate::SyncError;
use crate::book::{Book, BookStore, File, Source};
use crate::disk::shown;
use crate::graph::{Graph, find_tool, graph_of};
use crate::hub::{Standing, Uplink};
use crate::pass::{Halt, Marks, NewFile, Pass, SETTLE, guard};
use crate::place::{Place, target_path};
use crate::plan::{Choice, Decision, State};
use crate::rules::{Reason, SourceKind};
use crate::scan::{Instructions, LeftOut, LocalFile, scan};
use crate::watch::Watch;

/// How many excluded names a preview lists; the counts are always complete.
const SHOWN_LEFT_OUT: usize = 500;

/// How patient the worker is. Tests shorten it.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// A folder is looked at once nothing changed in it for this long...
    pub quiet: Duration,
    /// ...or this long after the first change, if it never gets quiet.
    pub longest: Duration,
    /// Every source is looked at this often without any event.
    pub regular: Duration,
    /// The first and the longest pause while the Hub cannot be reached.
    pub retry: (Duration, Duration),
    /// How long Git must have been quiet.
    pub settle: Duration,
    /// Whether to listen for changes at all; without it only the regular
    /// look finds them.
    pub listen: bool,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            quiet: Duration::from_millis(1500),
            longest: Duration::from_secs(30),
            regular: Duration::from_secs(300),
            retry: (Duration::from_secs(5), Duration::from_secs(300)),
            settle: SETTLE,
            listen: true,
        }
    }
}

/// What the worker is doing with a source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum Phase {
    /// Not looked at since the program started.
    Starting,
    Checking,
    Sending {
        done: usize,
        total: usize,
    },
    /// Looked at; waiting for a change.
    Watching,
    /// Paused by the person.
    Paused,
    /// The connection was ended; nothing is ever sent again.
    Stopped,
    /// The folder or its repository is not as agreed.
    Held {
        reason: &'static str,
    },
    /// The Hub cannot be reached; tried again by itself.
    Away {
        code: String,
    },
    /// The Hub does not take this connection any more: pair again.
    Unpaired {
        code: String,
    },
    /// The Hub does not let this person send now.
    Denied {
        code: String,
    },
    /// This machine cannot keep its state; nothing is sent.
    Broken {
        code: &'static str,
    },
}

struct Live {
    phase: Phase,
    /// Unix time of the last complete look.
    checked_at: Option<u64>,
    new_files: Vec<NewFile>,
    left_out: BTreeMap<Reason, usize>,
}

impl Live {
    fn new() -> Self {
        Self {
            phase: Phase::Starting,
            checked_at: None,
            new_files: Vec::new(),
            left_out: BTreeMap::new(),
        }
    }
}

/// What would be sent, before anything is. Made on this machine only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Preview {
    pub kind: SourceKind,
    pub root: String,
    pub folder: String,
    pub prefix: String,
    /// The branch checked out, without `refs/heads/`.
    pub branch: Option<String>,
    pub commit: Option<String>,
    pub files: Vec<LocalFile>,
    pub left_out: Vec<LeftOut>,
    pub left_out_counts: BTreeMap<Reason, usize>,
    /// What the repository tells AI agents, for the person to read first.
    pub instructions: Vec<Instructions>,
    /// Whether CodeGraph can tell what the chosen code uses.
    pub graph: Graph,
}

const HEADS: &str = "refs/heads/";

fn held(halt: Halt) -> SyncError {
    match halt {
        Halt::Held(code, message) => SyncError::new(code, message),
        Halt::Local(error) => error,
        _ => SyncError::new("git_busy", "the repository is changing"),
    }
}

impl Preview {
    /// Lists `picked`. Opens no connection.
    pub fn of(kind: SourceKind, picked: &Path, prefix: Option<&str>) -> Result<Self, SyncError> {
        Self::at(&Place::choose(kind, picked, prefix)?)
    }

    fn at(place: &Place) -> Result<Self, SyncError> {
        let checkout = match &place.repo {
            None => None,
            Some(repo) => {
                let checkout = repo
                    .checkout()
                    .map_err(|message| SyncError::new("git_unreadable", message))?;
                // Refuses what could not be sent from: no branch, or Git at
                // work.
                guard(
                    place,
                    checkout.branch.as_deref().or(Some("")),
                    Duration::ZERO,
                )
                .map_err(held)?;
                Some(checkout)
            }
        };
        let found = scan(place)?;
        let counts = found.counts();
        let mut left_out = found.left_out;
        left_out.truncate(SHOWN_LEFT_OUT);
        Ok(Self {
            kind: place.kind,
            root: shown(&place.root),
            folder: place.folder.clone(),
            prefix: place.prefix.clone(),
            branch: checkout
                .as_ref()
                .and_then(|checkout| checkout.branch.as_deref())
                .map(short),
            commit: checkout.and_then(|checkout| checkout.commit),
            files: found.files,
            left_out,
            left_out_counts: counts,
            instructions: found.instructions,
            graph: graph_of(place, find_tool(std::env::var_os("PATH")).as_deref()),
        })
    }
}

fn short(branch: &str) -> String {
    branch.strip_prefix(HEADS).unwrap_or(branch).to_owned()
}

/// What a person agreed to after a preview.
#[derive(Debug, Clone)]
pub struct Agreement {
    /// The branch the preview showed.
    pub branch: Option<String>,
    /// Relative paths, from the preview.
    pub files: Vec<String>,
    /// They read what the repository tells AI agents, if it does.
    pub instructions_read: bool,
}

/// One side of a file against the text on this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Absent,
    Same,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileView {
    pub rel: String,
    pub path: Option<String>,
    pub state: State,
    pub why: Option<String>,
    /// The file changed since it last agreed with the Hub.
    pub changed_here: bool,
    /// The person's draft on the Hub.
    pub draft: Side,
    /// The version everybody reads.
    pub published: Side,
    pub document_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceView {
    pub id: String,
    pub kind: SourceKind,
    pub root: String,
    pub folder: String,
    pub prefix: String,
    pub branch: Option<String>,
    #[serde(flatten)]
    pub phase: Phase,
    pub checked_at: Option<u64>,
    pub files: Vec<FileView>,
    pub new_files: Vec<NewFile>,
    pub left_out_counts: BTreeMap<Reason, usize>,
}

/// One uploading credential of this machine and the folders that use it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UplinkView {
    pub binding_id: String,
    pub hub: String,
    pub project_id: String,
    pub project_name: Option<String>,
    pub device_label: String,
    pub expires_at: String,
    /// Ended here, still to be revoked at the Hub.
    pub stopped: bool,
    pub sources: Vec<SourceView>,
}

enum Msg {
    /// Something changed in the folder of this source.
    Touched(String),
    /// Look at it now.
    Now(String),
    /// The book changed.
    Book,
    Quit,
}

struct Shared {
    home: Home,
    book: BookStore,
    timing: Timing,
    /// Held while anything is sent. Whoever stops a source takes it
    /// afterwards, and knows that nothing is under way any more.
    working: Mutex<()>,
    live: Mutex<HashMap<String, Live>>,
    closing: AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn live<T>(&self, source_id: &str, change: impl FnOnce(&mut Live) -> T) -> T {
        change(
            lock(&self.live)
                .entry(source_id.to_owned())
                .or_insert_with(Live::new),
        )
    }

    fn record(&self, binding_id: &str) -> Result<BindingRecord, SyncError> {
        self.home
            .load()
            .map_err(|message| SyncError::new("state_damaged", message))?
            .into_iter()
            .find(|record| record.binding_id == binding_id && record.purpose == Purpose::Sync)
            .ok_or_else(|| SyncError::new("pair_again", "this connection is not on this machine"))
    }

    /// Revokes a stopped credential at the Hub and forgets it here.
    /// `Ok(false)` when the Hub could not be asked.
    fn finish(&self, binding_id: &str) -> Result<bool, SyncError> {
        if let Ok(record) = self.record(binding_id) {
            let revoked = Session::open(&self.home, record).and_then(|mut hub| hub.revoke());
            match revoked {
                Ok(_) => {}
                // It does not work any more, which is what was wanted.
                Err(failure) if failure.exit == EXIT_PAIR_AGAIN => {}
                Err(_) => return Ok(false),
            }
        }
        self.forget(binding_id)?;
        Ok(true)
    }

    fn forget(&self, binding_id: &str) -> Result<(), SyncError> {
        self.home
            .remove(binding_id)
            .map_err(|message| SyncError::new("state_not_saved", message))?;
        self.book.change(|book| {
            book.sources
                .retain(|source| source.binding_id != binding_id);
            book.stopped.retain(|id| id != binding_id);
        })
    }
}

pub struct Syncer {
    shared: Arc<Shared>,
    tell: Sender<Msg>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for Syncer {
    fn drop(&mut self) {
        self.shared.closing.store(true, Ordering::SeqCst);
        let _ = self.tell.send(Msg::Quit);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn new_id() -> Result<String, SyncError> {
    let mut raw = [0u8; 16];
    getrandom::fill(&mut raw)
        .map_err(|error| SyncError::new("no_randomness", error.to_string()))?;
    Ok(raw.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// The branch agreed to and everything the folder offers on it, if every
/// approved file is among that.
fn agreed(
    place: &Place,
    agreement: &Agreement,
) -> Result<(Option<String>, HashSet<String>), SyncError> {
    let branch = agreement
        .branch
        .as_ref()
        .map(|branch| format!("{HEADS}{branch}"));
    guard(place, branch.as_deref(), Duration::ZERO).map_err(held)?;
    let found = scan(place)?;
    if !found.instructions.is_empty() && !agreement.instructions_read {
        return Err(SyncError::new(
            "instructions_unread",
            "read what the repository tells AI agents first",
        ));
    }
    if agreement.files.is_empty() {
        return Err(SyncError::new("nothing_chosen", "choose at least one file"));
    }
    let offered: HashSet<String> = found.files.into_iter().map(|file| file.rel).collect();
    for rel in &agreement.files {
        if !offered.contains(rel) {
            return Err(SyncError::new(
                "file_not_offered",
                format!("{rel} is not among the files that may be sent"),
            ));
        }
    }
    Ok((branch, offered))
}

impl Syncer {
    /// `dir` holds the state and the uploading credentials, apart from the
    /// ones AI clients use. Creates nothing until there is something to
    /// keep.
    pub fn open(dir: PathBuf, timing: Timing) -> Result<Self, SyncError> {
        let shared = Arc::new(Shared {
            home: Home::at(dir.clone()),
            book: BookStore::open(dir)?,
            timing,
            working: Mutex::new(()),
            live: Mutex::default(),
            closing: AtomicBool::new(false),
        });
        let (tell, told) = channel();
        let worker = Worker {
            shared: Arc::clone(&shared),
            told,
            tell: tell.clone(),
            slots: HashMap::new(),
            endings: HashMap::new(),
        };
        Ok(Self {
            shared,
            tell,
            worker: Some(std::thread::spawn(move || worker.run())),
        })
    }

    /// Where a pairing for uploading stores its credential.
    pub fn home(&self) -> &Home {
        &self.shared.home
    }

    fn wake(&self, message: Msg) {
        let _ = self.tell.send(message);
    }

    /// Starts sending the files a person agreed to.
    pub fn add_source(
        &self,
        binding_id: &str,
        kind: SourceKind,
        picked: &Path,
        prefix: Option<&str>,
        agreement: &Agreement,
    ) -> Result<String, SyncError> {
        self.shared.record(binding_id)?;
        let place = Place::choose(kind, picked, prefix)?;
        let (branch, _) = agreed(&place, agreement)?;
        let source = Source {
            id: new_id()?,
            binding_id: binding_id.to_owned(),
            kind,
            root: shown(&place.root),
            folder: place.folder.clone(),
            prefix: place.prefix.clone(),
            branch,
            paused: false,
            files: agreement
                .files
                .iter()
                .map(|rel| (rel.clone(), File::new()))
                .collect(),
        };
        let id = source.id.clone();
        self.shared.book.change(|book| {
            if book.is_stopped(binding_id) {
                return Err(SyncError::new("pair_again", "this connection was ended"));
            }
            let same = |known: &Source| {
                (&known.binding_id, known.kind, &known.root, &known.folder)
                    == (&source.binding_id, kind, &source.root, &source.folder)
            };
            if book.sources.iter().any(same) {
                return Err(SyncError::new(
                    "already_a_source",
                    "this folder is already sent to this project",
                ));
            }
            book.sources.push(source);
            Ok(())
        })??;
        self.wake(Msg::Book);
        Ok(id)
    }

    fn source(&self, source_id: &str) -> Result<Source, SyncError> {
        self.shared
            .book
            .read()
            .source(source_id)
            .cloned()
            .ok_or_else(|| SyncError::new("no_such_source", "this folder is not a source"))
    }

    /// The folder of a source as it is now, to agree to more files or to
    /// another branch.
    pub fn preview_source(&self, source_id: &str) -> Result<Preview, SyncError> {
        let source = self.source(source_id)?;
        Preview::at(&Place::reopen(
            source.kind,
            &source.root,
            &source.folder,
            &source.prefix,
        )?)
    }

    /// From now on exactly the agreed files are sent, from the branch the
    /// preview showed. What is known about files that stay is kept, and so
    /// are approved files the preview could not show because they are gone:
    /// they are still on the Hub. On another branch that means nothing.
    pub fn agree(&self, source_id: &str, agreement: &Agreement) -> Result<(), SyncError> {
        let source = self.source(source_id)?;
        let place = Place::reopen(source.kind, &source.root, &source.folder, &source.prefix)?;
        let (branch, offered) = agreed(&place, agreement)?;
        self.change_source(source_id, |source| {
            let mut known = std::mem::take(&mut source.files);
            source.files = agreement
                .files
                .iter()
                .map(|rel| (rel.clone(), known.remove(rel).unwrap_or_default()))
                .collect();
            if source.branch == branch {
                known.retain(|rel, _| !offered.contains(rel));
                source.files.append(&mut known);
            }
            source.branch = branch;
        })?;
        self.wake(Msg::Now(source_id.to_owned()));
        Ok(())
    }

    fn change_source(
        &self,
        source_id: &str,
        change: impl FnOnce(&mut Source),
    ) -> Result<(), SyncError> {
        self.shared
            .book
            .change(|book| match book.source_mut(source_id) {
                Some(source) => {
                    change(source);
                    Ok(())
                }
                None => Err(SyncError::new(
                    "no_such_source",
                    "this folder is not a source",
                )),
            })?
    }

    /// Settles a conflict the way the person chose, for the texts they saw.
    pub fn decide(&self, source_id: &str, rel: &str, choice: Choice) -> Result<(), SyncError> {
        let mut decided = false;
        self.change_source(source_id, |source| {
            let Some(file) = source.files.get_mut(rel) else {
                return;
            };
            let open = matches!(file.state, State::Conflict | State::KeptHub);
            if let (true, Some(sha256)) = (open, file.local.clone()) {
                file.decision = Some(Decision {
                    choice,
                    sha256,
                    head: match &file.hub {
                        Some(Standing::Document { head, .. }) => {
                            head.as_ref().map(|head| head.revision_id.clone())
                        }
                        _ => None,
                    },
                });
                decided = true;
            }
        })?;
        if !decided {
            return Err(SyncError::new(
                "no_conflict",
                "there is nothing to decide here",
            ));
        }
        self.wake(Msg::Now(source_id.to_owned()));
        Ok(())
    }

    /// Nothing is under way any more when this returns.
    fn wait(&self) {
        drop(lock(&self.shared.working));
    }

    pub fn pause(&self, source_id: &str, paused: bool) -> Result<(), SyncError> {
        self.change_source(source_id, |source| source.paused = paused)?;
        if paused {
            self.wait();
        }
        self.wake(Msg::Now(source_id.to_owned()));
        Ok(())
    }

    /// Looks at the folder and the Hub now.
    pub fn check_now(&self, source_id: &str) -> Result<(), SyncError> {
        self.source(source_id)?;
        self.wake(Msg::Now(source_id.to_owned()));
        Ok(())
    }

    /// Stops sending one folder. What was sent stays on the Hub.
    pub fn remove_source(&self, source_id: &str) -> Result<(), SyncError> {
        self.source(source_id)?;
        self.shared
            .book
            .change(|book| book.sources.retain(|source| source.id != source_id))?;
        self.wait();
        self.wake(Msg::Book);
        Ok(())
    }

    /// Ends a connection: nothing is sent after this returns, ever. `true`
    /// when the Hub revoked the credential already; else the worker does it
    /// once the Hub can be reached.
    pub fn disconnect(&self, binding_id: &str) -> Result<bool, SyncError> {
        self.shared.record(binding_id)?;
        let stopped = self.shared.book.change(|book| {
            if !book.is_stopped(binding_id) {
                book.stopped.push(binding_id.to_owned());
            }
        });
        if let Err(error) = stopped {
            // The mark cannot be kept: without the credential nothing can
            // be sent either, now or after a restart.
            let _ = self.shared.home.remove(binding_id);
            self.wait();
            return Err(error);
        }
        self.wait();
        let done = self.shared.finish(binding_id);
        self.wake(Msg::Book);
        done
    }

    /// Forgets an ended connection the Hub could not be told about. The
    /// person then revokes it on the Web.
    pub fn abandon(&self, binding_id: &str) -> Result<(), SyncError> {
        if !self.shared.book.read().is_stopped(binding_id) {
            return Err(SyncError::new("not_stopped", "end the connection first"));
        }
        let _working = lock(&self.shared.working);
        self.shared.forget(binding_id)
    }

    /// Every connection for uploading and its folders. Asks nobody.
    pub fn overview(&self) -> Result<Vec<UplinkView>, SyncError> {
        let records = self
            .shared
            .home
            .load()
            .map_err(|message| SyncError::new("state_damaged", message))?;
        let book = self.shared.book.read().clone();
        let mut live = lock(&self.shared.live);
        Ok(records
            .into_iter()
            .filter(|record| record.purpose == Purpose::Sync)
            .map(|record| UplinkView {
                stopped: book.is_stopped(&record.binding_id),
                sources: book
                    .sources
                    .iter()
                    .filter(|source| source.binding_id == record.binding_id)
                    .map(|source| {
                        let live = live.entry(source.id.clone()).or_insert_with(Live::new);
                        source_view(&book, source, live)
                    })
                    .collect(),
                binding_id: record.binding_id,
                hub: record.hub,
                project_id: record.project_id,
                project_name: record.project_name,
                device_label: record.device_label,
                expires_at: record.refresh_expires_at,
            })
            .collect())
    }
}

fn source_view(book: &Book, source: &Source, live: &Live) -> SourceView {
    SourceView {
        id: source.id.clone(),
        kind: source.kind,
        root: source.root.clone(),
        folder: source.folder.clone(),
        prefix: source.prefix.clone(),
        branch: source.branch.as_deref().map(short),
        phase: if book.is_stopped(&source.binding_id) {
            Phase::Stopped
        } else if source.paused {
            Phase::Paused
        } else {
            live.phase.clone()
        },
        checked_at: live.checked_at,
        files: source
            .files
            .iter()
            .map(|(rel, file)| file_view(source, rel, file))
            .collect(),
        new_files: live.new_files.clone(),
        left_out_counts: live.left_out.clone(),
    }
}

fn file_view(source: &Source, rel: &str, file: &File) -> FileView {
    let side = |sha256: Option<&str>| match (sha256, file.local.as_deref()) {
        (None, _) => Side::Absent,
        (Some(there), Some(here)) if there == here => Side::Same,
        (Some(_), _) => Side::Other,
    };
    let (document_id, head, draft) = match &file.hub {
        Some(Standing::Document {
            document_id,
            head,
            draft,
        }) => (Some(document_id.clone()), head.as_ref(), draft.as_ref()),
        _ => (None, None, None),
    };
    FileView {
        rel: rel.to_owned(),
        path: target_path(source.kind, &source.prefix, rel),
        state: file.state,
        why: file.why.clone(),
        changed_here: file.local.is_some()
            && file.link.as_ref().map(|link| &link.sha256) != file.local.as_ref(),
        draft: side(draft.map(|draft| draft.sha256.as_str())),
        published: side(head.map(|head| head.sha256.as_str())),
        document_id,
    }
}

// -------------------------------------------------------------- worker ----

/// When a source is looked at next.
struct Slot {
    /// Regardless of events; `None` when only the person can help.
    timer: Option<Instant>,
    /// The first and the last change since the last look.
    touched: Option<(Instant, Instant)>,
    /// Events do not shorten the wait for a Hub that is away.
    not_before: Option<Instant>,
    attempts: u32,
    watch: Option<Watch>,
    /// The folder may be another one by now, and a watch on the old one
    /// stays silent: start a new one at the next look.
    rewatch: bool,
    marks: Marks,
}

impl Slot {
    fn new(now: Instant) -> Self {
        Self {
            timer: Some(now),
            touched: None,
            not_before: None,
            attempts: 0,
            watch: None,
            rewatch: true,
            marks: Marks::default(),
        }
    }

    fn due(&self, timing: &Timing) -> Option<Instant> {
        let changed = self
            .touched
            .map(|(first, last)| (last + timing.quiet).min(first + timing.longest));
        let changed = match (changed, self.not_before) {
            (Some(at), Some(earliest)) => Some(at.max(earliest)),
            (at, _) => at,
        };
        match (changed, self.timer) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

fn backoff(attempts: u32, (first, most): (Duration, Duration)) -> Duration {
    first.saturating_mul(1 << attempts.min(10)).min(most)
}

/// The worker wakes at least this often, so that a jump of the clock (the
/// machine slept) is noticed soon.
const TICK: Duration = Duration::from_secs(30);

/// Whether far more time passed than the worker waited for.
fn slept(asked: Duration, passed: Duration) -> bool {
    passed > asked + Duration::from_secs(20)
}

struct Worker {
    shared: Arc<Shared>,
    told: Receiver<Msg>,
    tell: Sender<Msg>,
    slots: HashMap<String, Slot>,
    /// Stopped credentials still to be revoked: when, and which attempt.
    endings: HashMap<String, (Instant, u32)>,
}

impl Worker {
    fn run(mut self) {
        loop {
            self.follow_book();
            let now = Instant::now();
            self.end_connections(now);
            let due: Vec<String> = self
                .slots
                .iter()
                .filter(|(_, slot)| slot.due(&self.shared.timing).is_some_and(|at| at <= now))
                .map(|(id, _)| id.clone())
                .collect();
            for id in due {
                if self.shared.closing.load(Ordering::SeqCst) {
                    return;
                }
                self.look(&id);
            }
            if !self.wait() {
                return;
            }
        }
    }

    /// One slot for each source that may send, one entry for each
    /// credential to revoke.
    fn follow_book(&mut self) {
        let now = Instant::now();
        let book = self.shared.book.read();
        for source in &book.sources {
            if book.running(&source.id).is_some() {
                self.slots
                    .entry(source.id.clone())
                    .or_insert_with(|| Slot::new(now));
            }
        }
        self.slots.retain(|id, _| book.running(id).is_some());
        for id in &book.stopped {
            self.endings.entry(id.clone()).or_insert_with(|| {
                // `disconnect` has just tried it itself, or the program
                // starts and nobody has.
                (now + Duration::from_millis(500), 0)
            });
        }
        self.endings.retain(|id, _| book.is_stopped(id));
        lock(&self.shared.live).retain(|id, _| book.source(id).is_some());
    }

    fn end_connections(&mut self, now: Instant) {
        for (id, (at, attempts)) in &mut self.endings {
            if *at > now {
                continue;
            }
            let _working = lock(&self.shared.working);
            if self.shared.book.read().is_stopped(id) && !matches!(self.shared.finish(id), Ok(true))
            {
                *at = Instant::now() + backoff(*attempts, self.shared.timing.retry);
                *attempts += 1;
            }
        }
        let book = self.shared.book.read();
        self.endings.retain(|id, _| book.is_stopped(id));
    }

    /// Waits for the next thing to do. `false` when the program closes.
    fn wait(&mut self) -> bool {
        let now = Instant::now();
        let next = self
            .slots
            .values()
            .filter_map(|slot| slot.due(&self.shared.timing))
            .chain(self.endings.values().map(|(at, _)| *at))
            .min();
        let asked = next.map_or(TICK, |at| at.saturating_duration_since(now).min(TICK));
        let before = SystemTime::now();
        let mut message = match self.told.recv_timeout(asked) {
            Ok(message) => Some(message),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return false,
        };
        if slept(asked, before.elapsed().unwrap_or_default()) {
            // Whatever changed while the machine slept sent no event.
            let now = Instant::now();
            for slot in self.slots.values_mut() {
                slot.timer = Some(now);
                slot.not_before = None;
                slot.rewatch = true;
            }
        }
        while let Some(told) = message {
            let now = Instant::now();
            match told {
                Msg::Quit => return false,
                Msg::Book => {}
                Msg::Touched(id) => {
                    if let Some(slot) = self.slots.get_mut(&id) {
                        let first = slot.touched.map_or(now, |(first, _)| first);
                        slot.touched = Some((first, now));
                    }
                }
                Msg::Now(id) => {
                    if let Some(slot) = self.slots.get_mut(&id) {
                        slot.timer = Some(now);
                        slot.not_before = None;
                    }
                }
            }
            message = self.told.try_recv().ok();
        }
        true
    }

    fn look(&mut self, id: &str) {
        let shared = Arc::clone(&self.shared);
        let _working = lock(&shared.working);
        let Some(source) = shared.book.read().running(id).cloned() else {
            return;
        };
        let Some(slot) = self.slots.get_mut(id) else {
            return;
        };
        // Before the folder is listed, so that no change falls in between.
        let quiet = slot.touched.take().is_none();
        if shared.timing.listen && (quiet || slot.watch.is_none() || slot.rewatch) {
            slot.rewatch = false;
            let (tell, id) = (self.tell.clone(), id.to_owned());
            slot.watch = Place::reopen(source.kind, &source.root, &source.folder, &source.prefix)
                .ok()
                .and_then(|place| {
                    Watch::start(&place, move || {
                        let _ = tell.send(Msg::Touched(id.clone()));
                    })
                });
        }
        shared.live(id, |live| live.phase = Phase::Checking);
        let outcome = pass(&shared, &source, &mut slot.marks);
        let timing = &shared.timing;
        let now = Instant::now();
        slot.not_before = None;
        let attempts = std::mem::take(&mut slot.attempts);
        let phase = match outcome {
            Ok(done) => {
                slot.timer = Some(now + timing.regular);
                if done.again {
                    // Something kept this from being settled; do not spin.
                    slot.attempts = attempts + 1;
                    slot.timer = Some(now + backoff(attempts, (timing.quiet, timing.regular)));
                }
                shared.live(id, |live| {
                    live.checked_at = SystemTime::now()
                        .duration_since(SystemTime::UNIX_EPOCH)
                        .ok()
                        .map(|age| age.as_secs());
                    live.new_files = done.new_files;
                    live.left_out = done.left_out;
                });
                Phase::Watching
            }
            Err(Halt::Stopped) => return,
            Err(Halt::Again) => {
                slot.attempts = attempts + 1;
                slot.timer = Some(now + backoff(attempts, (timing.quiet, timing.regular)));
                Phase::Checking
            }
            Err(Halt::Held(reason, _)) => {
                let wait = if reason == "git_busy" {
                    slot.attempts = attempts + 1;
                    backoff(attempts, (timing.settle.max(timing.quiet), timing.longest))
                } else {
                    slot.rewatch = true;
                    timing.regular
                };
                slot.timer = Some(now + wait);
                Phase::Held { reason }
            }
            Err(Halt::Away(failure)) => {
                slot.attempts = attempts + 1;
                let at = now + backoff(attempts, timing.retry);
                slot.timer = Some(at);
                slot.not_before = Some(at);
                Phase::Away {
                    code: failure.code.unwrap_or_else(|| "hub_unavailable".into()),
                }
            }
            Err(Halt::Unpaired(failure)) => {
                slot.timer = None;
                slot.watch = None;
                Phase::Unpaired {
                    code: failure.code.unwrap_or_else(|| "pair_again".into()),
                }
            }
            Err(Halt::Denied(failure)) => {
                let at = now + timing.regular;
                slot.timer = Some(at);
                slot.not_before = Some(at);
                Phase::Denied {
                    code: failure.code.unwrap_or_else(|| "refused".into()),
                }
            }
            Err(Halt::Local(error)) => {
                slot.timer = Some(now + timing.regular);
                Phase::Broken { code: error.code }
            }
        };
        shared.live(id, |live| live.phase = phase);
    }
}

fn pass(shared: &Shared, source: &Source, marks: &mut Marks) -> Result<crate::pass::Done, Halt> {
    let unpaired =
        |message: String| Halt::Unpaired(rag_bridge::hub::Failure::pair_again(None, message));
    let record = shared
        .record(&source.binding_id)
        .map_err(|error| match error.code {
            "pair_again" => unpaired(error.message),
            _ => Halt::Local(error),
        })?;
    let session = Session::open(&shared.home, record).map_err(Halt::Away)?;
    Pass {
        book: &shared.book,
        source_id: &source.id,
        hub: &mut Uplink::new(session),
        marks,
        settle: shared.timing.settle,
        closing: &shared.closing,
        progress: &|done, total| {
            shared.live(&source.id, |live| {
                live.phase = Phase::Sending { done, total }
            });
        },
    }
    .run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_waits_for_quiet_but_not_forever() {
        let timing = Timing::default();
        let start = Instant::now();
        let mut slot = Slot::new(start);
        slot.timer = Some(start + timing.regular);
        assert_eq!(slot.due(&timing), Some(start + timing.regular));
        // Saves keep coming: each pushes the look back, up to the limit.
        let second = Duration::from_secs(1);
        slot.touched = Some((start, start + second));
        assert_eq!(slot.due(&timing), Some(start + second + timing.quiet));
        slot.touched = Some((start, start + 60 * second));
        assert_eq!(slot.due(&timing), Some(start + timing.longest));
        // While the Hub is away an event does not hurry anything.
        slot.not_before = Some(start + 100 * second);
        assert_eq!(slot.due(&timing), Some(start + 100 * second));
        slot.timer = None;
        slot.touched = None;
        assert_eq!(slot.due(&timing), None, "only the person can help");
    }

    #[test]
    fn pauses_grow_to_a_limit_and_a_long_sleep_is_noticed() {
        let retry = (Duration::from_secs(5), Duration::from_secs(300));
        let secs: Vec<u64> = (0..9).map(|n| backoff(n, retry).as_secs()).collect();
        assert_eq!(secs, [5, 10, 20, 40, 80, 160, 300, 300, 300]);
        assert_eq!(backoff(u32::MAX, retry).as_secs(), 300);
        assert!(!slept(TICK, TICK + Duration::from_secs(5)));
        assert!(slept(TICK, Duration::from_secs(8 * 3600)));
    }
}
