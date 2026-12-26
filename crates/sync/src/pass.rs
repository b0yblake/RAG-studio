//! One look at a source: list the folder, compare the approved files with
//! the Hub, send what continues what this machine knows.
//!
//! Between listing and sending the world may change, so right before each
//! file is sent, all of this is asked again: may the source still send, is
//! the same branch of the same commit still checked out, does the file
//! still pass every rule, and is its text still the one that was decided
//! about. If not, nothing is sent and the next pass starts over.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use rag_bridge::hub::{EXIT_NETWORK, EXIT_PAIR_AGAIN, Failure};
use serde::Serialize;

use crate::SyncError;
use crate::book::{BookStore, Refusal, Source};
use crate::disk::NoText;
use crate::git::{Checkout, Committed, Mark};
use crate::hub::{Hub, Standing, Target, Upload};
use crate::place::Place;
use crate::plan::{DraftRef, Link, State, Step, decide};
use crate::rules::Reason;
use crate::scan::{LocalFile, Scan, recheck, scan, sha256_hex};

/// Why a pass ended early. Nothing is lost: the next one starts over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Halt {
    /// Paused, stopped or removed by the person.
    Stopped,
    /// The folder or its repository is not as agreed; the reason is stable.
    Held(&'static str, String),
    /// Something changed while the pass was running.
    Again,
    /// The Hub cannot be reached or has no time.
    Away(Failure),
    /// The credential does not work any more: only a new pairing helps.
    Unpaired(Failure),
    /// The Hub does not let this person or device send now.
    Denied(Failure),
    /// This machine cannot keep its state.
    Local(SyncError),
}

impl From<SyncError> for Halt {
    fn from(error: SyncError) -> Self {
        match error.code {
            "state_not_saved" | "state_damaged" => Self::Local(error),
            code => Self::Held(code, error.message),
        }
    }
}

/// A file in the folder that nobody approved yet. Its name stays here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NewFile {
    pub rel: String,
    pub path: String,
    pub size: usize,
    /// An approved file that is gone and had this very text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub renamed_from: Option<String>,
}

/// What a pass saw and did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Done {
    pub sent: usize,
    pub new_files: Vec<NewFile>,
    pub left_out: BTreeMap<Reason, usize>,
    /// Something was not as decided: look again soon.
    pub again: bool,
}

/// How long Git must have been quiet before its files are believed.
pub const SETTLE: Duration = Duration::from_secs(2);

/// Whether the repository is where the person agreed to send from.
pub fn guard(
    place: &Place,
    branch: Option<&str>,
    settle: Duration,
) -> Result<Option<Checkout>, Halt> {
    let held = |code, message: &str| Err(Halt::Held(code, message.to_owned()));
    let (repo, branch) = match (&place.repo, branch) {
        (None, None) => return Ok(None),
        (Some(repo), Some(branch)) => (repo, branch),
        _ => {
            return held(
                "repository_changed",
                "the folder is not in the repository it was in",
            );
        }
    };
    let checkout = match repo.checkout() {
        Ok(checkout) => checkout,
        Err(message) => return Err(Halt::Held("git_unreadable", message)),
    };
    if checkout.busy {
        return held("git_busy", "a Git command has not finished");
    }
    match checkout.branch.as_deref() {
        Some(now) if now == branch => {}
        Some(_) => return held("other_branch", "another branch is checked out"),
        None => return held("detached_head", "no branch is checked out"),
    }
    let fresh = checkout.index.is_some_and(|written| {
        SystemTime::now()
            .duration_since(written)
            // Written "in the future": the clock was set back.
            .is_ok_and(|age| age < settle)
    });
    if fresh {
        return held("git_busy", "Git has just written its index");
    }
    Ok(Some(checkout))
}

/// The committed files, listed once for each commit.
#[derive(Default)]
pub struct Marks {
    committed: Option<Committed>,
}

impl Marks {
    fn of(
        &mut self,
        place: &Place,
        checkout: Option<&Checkout>,
        rel: &str,
        text: &str,
    ) -> Option<Mark> {
        let repo = place.repo.as_ref()?;
        let commit = checkout?.commit.as_deref()?;
        if self
            .committed
            .as_ref()
            .is_none_or(|known| known.commit() != commit)
        {
            let folder = place.repo_path(&place.folder)?;
            self.committed = repo.committed(commit, folder.trim_matches('/'));
        }
        let modified = match &self.committed {
            Some(committed) => Some(committed.modified(&place.repo_path(rel)?, text)),
            None => None,
        };
        Some(Mark {
            commit: commit.to_owned(),
            modified,
        })
    }
}

/// What the Hub said about one text.
enum Sent {
    Yes,
    /// Not as decided any more.
    Changed,
    No,
}

pub struct Pass<'a> {
    pub book: &'a BookStore,
    pub source_id: &'a str,
    pub hub: &'a mut dyn Hub,
    pub marks: &'a mut Marks,
    pub settle: Duration,
    /// The program is closing: send nothing more.
    pub closing: &'a AtomicBool,
    /// Told before each file: how many were sent of how many.
    pub progress: &'a dyn Fn(usize, usize),
}

impl Pass<'_> {
    fn source(&self) -> Result<Source, Halt> {
        self.book
            .read()
            .running(self.source_id)
            .cloned()
            .ok_or(Halt::Stopped)
    }

    pub fn run(&mut self) -> Result<Done, Halt> {
        let source = self.source()?;
        let place = Place::reopen(source.kind, &source.root, &source.folder, &source.prefix)?;
        let before = guard(&place, source.branch.as_deref(), self.settle)?;
        let found = scan(&place)?;
        let mut done = Done {
            new_files: new_files(&source, &found),
            left_out: found.counts(),
            ..Done::default()
        };
        // The listing is of one branch only if nothing moved meanwhile.
        if guard(&place, source.branch.as_deref(), self.settle)? != before {
            return Err(Halt::Again);
        }
        let here = self.note_absent(&source, &found)?;
        // Only names of approved files are asked about.
        let paths: Vec<&str> = here.iter().map(|file| file.path.as_str()).collect();
        let standings = if paths.is_empty() {
            Vec::new()
        } else {
            self.hub.compare(&paths).map_err(whole)?
        };
        let mut sending: Vec<(&LocalFile, Target)> = Vec::new();
        for (local, standing) in here.into_iter().zip(standings) {
            if let Some(target) = self.settle_file(&place, before.as_ref(), local, standing)? {
                sending.push((local, target));
            }
        }
        let all = sending.len();
        for (at, (local, target)) in sending.into_iter().enumerate() {
            (self.progress)(at, all);
            match self.send(&place, &source, before.as_ref(), local, &target)? {
                Sent::Yes => done.sent += 1,
                Sent::Changed => done.again = true,
                Sent::No => {}
            }
        }
        Ok(done)
    }

    /// Notes the approved files that are gone or excluded now, and returns
    /// the others.
    fn note_absent<'f>(
        &self,
        source: &Source,
        found: &'f Scan,
    ) -> Result<Vec<&'f LocalFile>, Halt> {
        let listed: HashMap<&str, &LocalFile> = found
            .files
            .iter()
            .map(|file| (file.rel.as_str(), file))
            .collect();
        let mut here = Vec::new();
        let mut absent = Vec::new();
        for rel in source.files.keys() {
            match listed.get(rel.as_str()) {
                Some(file) => here.push(*file),
                None => absent.push((rel, found.why_not(rel))),
            }
        }
        self.book.change(|book| {
            let Some(source) = book.source_mut(self.source_id) else {
                return;
            };
            for (rel, reason) in &absent {
                if let Some(file) = source.files.get_mut(*rel) {
                    absent_now(file, *reason);
                }
            }
        })?;
        Ok(here)
    }

    /// Decides about one file and notes it; a target when it is to be sent.
    fn settle_file(
        &mut self,
        place: &Place,
        checkout: Option<&Checkout>,
        local: &LocalFile,
        standing: Standing,
    ) -> Result<Option<Target>, Halt> {
        // From the book, not from the copy the pass began with: the person
        // may have decided something meanwhile.
        let known = {
            let book = self.book.read();
            match book.running(self.source_id) {
                None => return Err(Halt::Stopped),
                Some(source) => source.files.get(&local.rel).cloned(),
            }
        };
        let Some(known) = known else { return Ok(None) };
        let step = decide(
            &local.sha256,
            known.link.as_ref(),
            known.decision.as_ref(),
            &standing,
        );
        let refused = known
            .refused
            .as_ref()
            .filter(|refused| refused.sha256 == local.sha256);
        let (state, why, link, target) = match (step, refused) {
            (Step::Send(_), Some(refused)) => {
                (State::Refused, Some(refused.code.clone()), None, None)
            }
            (Step::Send(target), None) => (State::Waiting, None, None, Some(target)),
            (Step::Conflict(why), _) => (State::Conflict, Some(why.to_owned()), None, None),
            (Step::Refused(why), _) => (State::Refused, Some(why.to_owned()), None, None),
            (Step::Rest(state, link), _) => {
                let target = match (state, &link) {
                    (State::Drafted, Some(link)) => {
                        self.committed_since(place, checkout, local, link)
                    }
                    _ => None,
                };
                (state, None, link, target)
            }
        };
        self.book.file(self.source_id, &local.rel, |file| {
            file.set(state, why.as_deref());
            file.local = Some(local.sha256.clone());
            file.hub = Some(standing);
            if link.is_some() {
                file.link = link;
            }
        })?;
        Ok(target)
    }

    /// A draft sent before its text was committed gets the commit's mark
    /// once it is: the published version then names a real version of the
    /// repository. The text stays the same.
    fn committed_since(
        &mut self,
        place: &Place,
        checkout: Option<&Checkout>,
        local: &LocalFile,
        link: &Link,
    ) -> Option<Target> {
        let sent = link.git.as_ref()?;
        let commit = checkout?.commit.as_deref()?;
        if sent.modified == Some(false) || sent.commit == commit {
            return None;
        }
        let text = recheck(place, &local.rel).ok()?.ok()?;
        let mark = self.marks.of(place, checkout, &local.rel, &text)?;
        let draft = link.draft.as_ref()?;
        (mark.modified == Some(false) && sha256_hex(text.as_bytes()) == local.sha256).then(|| {
            Target::Save {
                document_id: link.document_id.clone(),
                draft_id: draft.id.clone(),
                etag: draft.etag.clone(),
            }
        })
    }

    fn send(
        &mut self,
        place: &Place,
        source: &Source,
        before: Option<&Checkout>,
        local: &LocalFile,
        target: &Target,
    ) -> Result<Sent, Halt> {
        let rel = local.rel.as_str();
        let text = match recheck(place, rel)? {
            Ok(text) => text,
            Err(why) => {
                self.book.file(self.source_id, rel, |file| {
                    absent_now(
                        file,
                        match why {
                            NoText::Gone => None,
                            NoText::LeftOut(reason) => Some(reason),
                        },
                    );
                })?;
                return Ok(Sent::No);
            }
        };
        if sha256_hex(text.as_bytes()) != local.sha256 {
            return Ok(Sent::Changed);
        }
        let git = self.marks.of(place, before, rel, &text);
        // After the text was read: a branch switched before that would be
        // seen here.
        if guard(place, source.branch.as_deref(), self.settle)?.as_ref() != before {
            return Err(Halt::Again);
        }
        // Last of all: has the person stopped it?
        if self.closing.load(Ordering::SeqCst) {
            return Err(Halt::Stopped);
        }
        match self.book.read().running(self.source_id) {
            None => return Err(Halt::Stopped),
            Some(source) if !source.files.contains_key(rel) => return Ok(Sent::No),
            Some(_) => {}
        }
        let stored = self.hub.put(&Upload {
            path: &local.path,
            content: &text,
            sha256: &local.sha256,
            git: git.as_ref(),
            target,
        });
        match stored {
            Ok(stored) => {
                self.book.file(self.source_id, rel, |file| {
                    file.set(State::Drafted, None);
                    file.link = Some(Link {
                        document_id: stored.document_id.clone(),
                        sha256: local.sha256.clone(),
                        base: stored.draft.base_revision_id.clone(),
                        draft: Some(DraftRef {
                            id: stored.draft.id.clone(),
                            etag: stored.draft.etag.clone(),
                        }),
                        git,
                    });
                    file.decision = None;
                    file.refused = None;
                    let head = match file.hub.take() {
                        Some(Standing::Document { head, .. }) => head,
                        _ => None,
                    };
                    file.hub = Some(Standing::Document {
                        document_id: stored.document_id,
                        head,
                        draft: Some(stored.draft),
                    });
                })?;
                Ok(Sent::Yes)
            }
            Err(failure) => match failure.code.as_deref() {
                Some(
                    "path_exists"
                    | "base_changed"
                    | "etag_mismatch"
                    | "publish_in_progress"
                    | "draft_closed"
                    | "document_withdrawn",
                ) => Ok(Sent::Changed),
                Some(
                    code @ ("secret_detected"
                    | "private_key_detected"
                    | "executable_html"
                    | "invalid_characters"
                    | "invalid_path"
                    | "path_mismatch"
                    | "unsupported_file_type"
                    | "unsupported_media_type"
                    | "media_type_mismatch"
                    | "document_too_large"
                    | "payload_too_large"),
                ) => {
                    self.book.file(self.source_id, rel, |file| {
                        file.set(State::Refused, Some(code));
                        file.refused = Some(Refusal {
                            sha256: local.sha256.clone(),
                            code: code.to_owned(),
                        });
                    })?;
                    Ok(Sent::No)
                }
                _ => Err(whole(failure)),
            },
        }
    }
}

fn absent_now(file: &mut crate::book::File, reason: Option<Reason>) {
    match reason {
        None => {
            file.set(State::Missing, None);
            file.local = None;
        }
        Some(reason) => {
            let code = serde_json::to_value(reason).unwrap_or_default();
            file.set(State::LeftOut, code.as_str());
        }
    }
}

/// A failure that is not about one file.
fn whole(failure: Failure) -> Halt {
    match (failure.exit, failure.code.as_deref()) {
        (EXIT_PAIR_AGAIN, _) => Halt::Unpaired(failure),
        (EXIT_NETWORK, _)
        | (_, Some("rate_limited" | "internal" | "unavailable" | "bad_reply")) => {
            Halt::Away(failure)
        }
        _ => Halt::Denied(failure),
    }
}

fn new_files(source: &Source, found: &Scan) -> Vec<NewFile> {
    let mut gone: HashMap<&str, &str> = HashMap::new();
    for (rel, file) in &source.files {
        let listed = found
            .files
            .binary_search_by(|local| local.rel.cmp(rel))
            .is_ok();
        if let Some(link) = file.link.as_ref().filter(|_| !listed) {
            gone.insert(&link.sha256, rel);
        }
    }
    found
        .files
        .iter()
        .filter(|local| !source.files.contains_key(&local.rel))
        .map(|local| NewFile {
            rel: local.rel.clone(),
            path: local.path.clone(),
            size: local.size,
            renamed_from: gone.get(local.sha256.as_str()).map(|rel| (*rel).to_owned()),
        })
        .collect()
}
