//! What this machine remembers about its sources: which folder goes to
//! which project, which files a person approved, and where each of them last
//! agreed with the Hub. `sources.json`, replaced as a whole.
//!
//! No text and no credential is kept here. The file is only believed as far
//! as it goes: a folder is opened again, a file checked again and the Hub
//! asked again before anything is sent. If it cannot be read, nothing is
//! sent and it is left as it is.

use std::collections::BTreeMap;
use std::fs::{File as Handle, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use rag_bridge::store::write_atomic;
use serde::{Deserialize, Serialize};

use crate::SyncError;
use crate::hub::Standing;
use crate::plan::{Decision, Link, State};
use crate::rules::SourceKind;

const FILE: &str = "sources.json";
const LOCK: &str = "sources.lock";
const VERSION: u32 = 1;

/// A text the Hub did not take, not to be offered again as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    pub sha256: String,
    pub code: String,
}

/// One approved file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct File {
    pub state: State,
    /// The stable reason of a conflict, a refusal or an exclusion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The text here when it was last looked at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<String>,
    /// The Hub when it was last asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub: Option<Standing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Link>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<Refusal>,
}

impl File {
    /// Approved, not looked at yet.
    pub fn new() -> Self {
        Self {
            state: State::Waiting,
            why: None,
            local: None,
            hub: None,
            link: None,
            decision: None,
            refused: None,
        }
    }

    pub fn set(&mut self, state: State, why: Option<&str>) {
        self.state = state;
        self.why = why.map(str::to_owned);
    }
}

impl Default for File {
    fn default() -> Self {
        Self::new()
    }
}

/// One folder a person agreed to send files of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    /// The uploading credential it uses, and so the Hub and the project.
    pub binding_id: String,
    pub kind: SourceKind,
    /// Real path of the root, as people write it.
    pub root: String,
    pub folder: String,
    pub prefix: String,
    /// The branch the person agreed to send from (`refs/heads/...`);
    /// `None` for a folder outside any repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default)]
    pub paused: bool,
    /// By relative path. Nothing else of the folder is ever sent.
    #[serde(default)]
    pub files: BTreeMap<String, File>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Book {
    pub version: u32,
    #[serde(default)]
    pub sources: Vec<Source>,
    /// Credentials that never send again; what is left to do is to revoke
    /// them at the Hub.
    #[serde(default)]
    pub stopped: Vec<String>,
}

impl Book {
    pub fn is_stopped(&self, binding_id: &str) -> bool {
        self.stopped.iter().any(|id| id == binding_id)
    }

    pub fn source(&self, id: &str) -> Option<&Source> {
        self.sources.iter().find(|source| source.id == id)
    }

    pub fn source_mut(&mut self, id: &str) -> Option<&mut Source> {
        self.sources.iter_mut().find(|source| source.id == id)
    }

    /// The source, if it may send at this moment.
    pub fn running(&self, id: &str) -> Option<&Source> {
        self.source(id)
            .filter(|source| !source.paused && !self.is_stopped(&source.binding_id))
    }
}

/// The book on disk and in memory; the two never differ except when the
/// disk refuses a change, which is then undone in memory as well.
///
/// One program at a time: a second one would write over a "stop" it never
/// read. The lock is taken when there is a folder to protect.
pub struct BookStore {
    dir: PathBuf,
    held: Mutex<Option<Handle>>,
    book: Mutex<Book>,
}

fn take(dir: &Path) -> Result<Handle, SyncError> {
    let failed = |message: String| SyncError::new("state_not_saved", message);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(LOCK))
        .map_err(|error| failed(error.to_string()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(SyncError::new(
            "already_running",
            "another RAG Studio of this account is sending files",
        )),
        Err(TryLockError::Error(error)) => Err(failed(error.to_string())),
    }
}

impl BookStore {
    pub fn open(dir: PathBuf) -> Result<Self, SyncError> {
        let held = if dir.is_dir() {
            Some(take(&dir)?)
        } else {
            None
        };
        let path = dir.join(FILE);
        let damaged = |message: String| {
            SyncError::new("state_damaged", format!("{}: {message}", path.display()))
        };
        let book = match std::fs::read(&path) {
            Ok(bytes) => {
                let book: Book =
                    serde_json::from_slice(&bytes).map_err(|error| damaged(error.to_string()))?;
                if book.version != VERSION {
                    return Err(damaged(format!("version {} is not known", book.version)));
                }
                book
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Book {
                version: VERSION,
                ..Book::default()
            },
            Err(error) => return Err(damaged(error.to_string())),
        };
        Ok(Self {
            dir,
            held: Mutex::new(held),
            book: Mutex::new(book),
        })
    }

    pub fn read(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the book, on disk first.
    pub fn change<T>(&self, change: impl FnOnce(&mut Book) -> T) -> Result<T, SyncError> {
        let mut book = self.read();
        let mut next = book.clone();
        let out = change(&mut next);
        if next != *book {
            let failed = |message: String| SyncError::new("state_not_saved", message);
            std::fs::create_dir_all(&self.dir).map_err(|error| failed(error.to_string()))?;
            let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
            if held.is_none() {
                *held = Some(take(&self.dir)?);
            }
            let json =
                serde_json::to_vec_pretty(&next).map_err(|error| failed(error.to_string()))?;
            write_atomic(&self.dir.join(FILE), &json).map_err(failed)?;
            *book = next;
        }
        Ok(out)
    }

    /// Changes one file of a source, if both are still there.
    pub fn file(
        &self,
        source_id: &str,
        rel: &str,
        change: impl FnOnce(&mut File),
    ) -> Result<(), SyncError> {
        self.change(|book| {
            if let Some(file) = book
                .source_mut(source_id)
                .and_then(|source| source.files.get_mut(rel))
            {
                change(file);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_book_survives_a_restart_and_a_damaged_one_is_left_alone() {
        let dir = tempfile::tempdir().expect("tmp");
        let at = || BookStore::open(dir.path().join("sync"));
        let store = at().expect("empty");
        assert!(!dir.path().join("sync").exists(), "reading writes nothing");
        store
            .change(|book| {
                book.stopped.push("b1".into());
                book.sources.push(Source {
                    id: "s1".into(),
                    binding_id: "b1".into(),
                    kind: SourceKind::Docs,
                    root: "C:\\kho".into(),
                    folder: "docs/rag".into(),
                    prefix: String::new(),
                    branch: Some("refs/heads/main".into()),
                    paused: false,
                    files: BTreeMap::from([("docs/rag/a.md".into(), File::new())]),
                });
            })
            .expect("save");
        store
            .file("s1", "docs/rag/a.md", |file| {
                file.set(State::Conflict, Some("base_changed"));
            })
            .expect("file");
        store
            .file("s1", "docs/rag/none.md", |_| panic!("no such file"))
            .expect("none");
        assert_eq!(at().err().expect("held").code, "already_running");
        let before = store.read().clone();
        drop(store);
        let again = at().expect("again");
        let book = again.read().clone();
        drop(again);
        assert_eq!(book, before);
        assert!(book.running("s1").is_none(), "stopped stays stopped");
        assert_eq!(
            book.source("s1").expect("source").files["docs/rag/a.md"]
                .why
                .as_deref(),
            Some("base_changed")
        );
        for text in ["{", r#"{"version":9}"#] {
            std::fs::write(dir.path().join("sync").join(FILE), text).expect("write");
            assert_eq!(at().err().expect("damaged").code, "state_damaged");
            let kept = std::fs::read_to_string(dir.path().join("sync").join(FILE)).expect("read");
            assert_eq!(kept, text);
        }
    }

    #[test]
    fn a_change_the_disk_refuses_did_not_happen() {
        let dir = tempfile::tempdir().expect("tmp");
        let store = BookStore::open(dir.path().join("sync")).expect("open");
        // A file where the folder should be.
        std::fs::write(dir.path().join("sync"), "x").expect("write");
        let error = store
            .change(|book| book.stopped.push("b1".into()))
            .expect_err("not saved");
        assert_eq!(error.code, "state_not_saved");
        assert!(store.read().stopped.is_empty());
    }
}
