//! Listing what a source would send, on this machine only (L11-T01).
//!
//! The walk never enters a link, an ignored, hidden, generated or
//! dependency folder, or another repository. What is left is opened, checked
//! and hashed. Nothing here talks to a network.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ignore::gitignore::{Gitignore, GitignoreBuilder, gitconfig_excludes_path};
use rag_core::paths::MAX_DOCUMENT_BYTES;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::SyncError;
use crate::disk::{self, NoText};
use crate::place::Place;
use crate::rules::{Reason, content_rule, file_rule, folder_rule};

/// Files one source may hold.
pub const MAX_FILES: usize = 2_000;
/// Names looked at before giving up: the folder is not one project.
pub const MAX_VISITED: usize = 100_000;
/// How much of an instruction file is shown to the person.
const INSTRUCTION_BYTES: usize = 16 * 1024;

/// A file that may be sent once a person agrees.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LocalFile {
    /// Relative to the root, `/` separated.
    pub rel: String,
    /// Where it goes on the Hub.
    pub path: String,
    pub sha256: String,
    pub size: usize,
}

/// A file or a whole folder that is never sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LeftOut {
    pub rel: String,
    pub folder: bool,
    pub reason: Reason,
}

/// Instructions for AI agents in the folder, for the person to read before
/// they agree to send anything.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Instructions {
    pub rel: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scan {
    pub files: Vec<LocalFile>,
    pub left_out: Vec<LeftOut>,
    pub instructions: Vec<Instructions>,
}

impl Scan {
    pub fn counts(&self) -> BTreeMap<Reason, usize> {
        let mut counts = BTreeMap::new();
        for item in &self.left_out {
            *counts.entry(item.reason).or_insert(0) += 1;
        }
        counts
    }

    /// Why `rel` is not among the files: left out itself or with a folder
    /// above it, or (`None`) not there.
    pub fn why_not(&self, rel: &str) -> Option<Reason> {
        self.left_out
            .iter()
            .find(|item| {
                item.rel == rel
                    || (item.folder
                        && rel
                            .strip_prefix(item.rel.as_str())
                            .is_some_and(|rest| rest.starts_with('/')))
            })
            .map(|item| item.reason)
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The ignore rules that apply in one folder: its own and those above it.
struct Rules {
    /// From the most general to the nearest.
    stack: Vec<Gitignore>,
}

fn ignore_file(root: &Path, file: &Path) -> Result<Option<Gitignore>, SyncError> {
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        // Not knowing what to leave out is a reason to stop, not to go on.
        Err(error) => {
            return Err(SyncError::new(
                "ignore_unreadable",
                format!("cannot read {}: {error}", disk::shown(file)),
            ));
        }
    };
    let mut builder = GitignoreBuilder::new(root);
    let _ = builder.case_insensitive(true);
    let text = String::from_utf8_lossy(&bytes);
    for line in text.trim_start_matches('\u{FEFF}').lines() {
        // Git skips a line it cannot read as a pattern, and so does this.
        let _ = builder.add_line(None, line);
    }
    builder
        .build()
        .map(Some)
        .map_err(|error| SyncError::new("ignore_unreadable", error.to_string()))
}

impl Rules {
    fn at(place: &Place) -> Result<Self, SyncError> {
        let top = place.repo.as_ref().map_or(&place.root, |repo| &repo.top);
        let mut stack = Vec::new();
        if let Some(global) = gitconfig_excludes_path() {
            stack.extend(ignore_file(top, &global)?);
        }
        if let Some(repo) = &place.repo {
            stack.extend(ignore_file(top, &repo.exclude_file())?);
        }
        // Folders between the top of the repository and the root.
        let mut above: Vec<PathBuf> = place
            .root
            .ancestors()
            .skip(1)
            .take_while(|dir| dir.starts_with(top))
            .map(Path::to_path_buf)
            .collect();
        above.reverse();
        for dir in above {
            stack.extend(ignore_file(&dir, &dir.join(".gitignore"))?);
        }
        Ok(Self { stack })
    }

    fn enter(&mut self, dir: &Path) -> Result<usize, SyncError> {
        let before = self.stack.len();
        self.stack
            .extend(ignore_file(dir, &dir.join(".gitignore"))?);
        Ok(before)
    }

    fn leave(&mut self, before: usize) {
        self.stack.truncate(before);
    }

    fn ignored(&self, path: &Path, folder: bool) -> bool {
        self.stack
            .iter()
            .rev()
            .map(|rules| rules.matched(path, folder))
            .find(|found| !found.is_none())
            .is_some_and(|found| found.is_ignore())
    }
}

struct Walk<'a> {
    place: &'a Place,
    rules: Rules,
    out: Scan,
    visited: usize,
    taken: BTreeSet<String>,
}

/// Lists the files `place` would send and what it leaves out.
pub fn scan(place: &Place) -> Result<Scan, SyncError> {
    let mut walk = Walk {
        rules: Rules::at(place)?,
        place,
        out: Scan::default(),
        visited: 0,
        taken: BTreeSet::new(),
    };
    walk.instructions_above()?;
    walk.down()?;
    let mut out = walk.out;
    out.files.sort_by(|a, b| a.rel.cmp(&b.rel));
    out.left_out.sort_by(|a, b| a.rel.cmp(&b.rel));
    out.instructions.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(out)
}

impl Walk<'_> {
    /// `AGENTS.md` and the like between the root and the folder that is
    /// read; those inside are met on the way.
    fn instructions_above(&mut self) -> Result<(), SyncError> {
        let mut rel = String::new();
        let parts: Vec<&str> = self
            .place
            .folder
            .split('/')
            .filter(|p| !p.is_empty())
            .collect();
        for part in &parts {
            let dir = disk::join(&self.place.root, &rel);
            let Ok(entries) = std::fs::read_dir(&dir) else {
                return Ok(());
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if file_rule(self.place.kind, &name) == Some(Reason::AgentInstructions) {
                    self.instruction(&child(&rel, &name));
                }
            }
            rel = child(&rel, part);
        }
        Ok(())
    }

    fn instruction(&mut self, rel: &str) {
        if let Ok(text) = disk::read_text(&self.place.root, rel, INSTRUCTION_BYTES) {
            self.out.instructions.push(Instructions {
                rel: rel.to_owned(),
                text,
            });
        }
    }

    /// Goes from the root down to the folder that is read, under the same
    /// rules as everything below it.
    fn down(&mut self) -> Result<(), SyncError> {
        let folder = self.place.folder.clone();
        let mut rel = String::new();
        self.rules.enter(&self.place.root)?;
        for part in folder.split('/').filter(|part| !part.is_empty()) {
            rel = child(&rel, part);
            let path = disk::join(&self.place.root, &rel);
            let meta = std::fs::symlink_metadata(&path).map_err(|error| {
                SyncError::new("folder_missing", format!("{}: {error}", disk::shown(&path)))
            })?;
            if let Some(reason) = self.folder_reason(&path, part, &meta) {
                self.leave_out(rel, true, reason);
                return Ok(());
            }
            self.rules.enter(&path)?;
        }
        self.folder(&rel)
    }

    fn folder_reason(&self, path: &Path, name: &str, meta: &std::fs::Metadata) -> Option<Reason> {
        let (link, hidden) = disk::entry_flags(meta);
        if link {
            return Some(Reason::Link);
        }
        if let Some(reason) = folder_rule(name) {
            return Some(reason);
        }
        if hidden {
            return Some(Reason::Hidden);
        }
        if self.rules.ignored(path, true) {
            return Some(Reason::Ignored);
        }
        path.join(".git")
            .exists()
            .then_some(Reason::OtherRepository)
    }

    fn leave_out(&mut self, rel: String, folder: bool, reason: Reason) {
        self.out.left_out.push(LeftOut {
            rel,
            folder,
            reason,
        });
    }

    /// One folder whose own rules are already on the stack.
    fn folder(&mut self, rel: &str) -> Result<(), SyncError> {
        let dir = disk::join(&self.place.root, rel);
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => {
                self.leave_out(rel.to_owned(), true, Reason::Unreadable);
                return Ok(());
            }
        };
        for entry in entries {
            self.visited += 1;
            if self.visited > MAX_VISITED {
                return Err(SyncError::new(
                    "folder_too_large",
                    format!("more than {MAX_VISITED} files and folders: choose a smaller folder"),
                ));
            }
            let Ok(entry) = entry else {
                self.leave_out(rel.to_owned(), true, Reason::Unreadable);
                continue;
            };
            let os_name = entry.file_name();
            let name = os_name.to_string_lossy().into_owned();
            let rel = child(rel, &name);
            if os_name.to_str().is_none() {
                self.leave_out(rel, false, Reason::UnsafeName);
                continue;
            }
            let path = entry.path();
            // Metadata of the entry itself, never of what a link points at.
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                if let Some(reason) = self.folder_reason(&path, &name, &meta) {
                    self.leave_out(rel, true, reason);
                    continue;
                }
                let before = self.rules.enter(&path)?;
                self.folder(&rel)?;
                self.rules.leave(before);
            } else if let Some(reason) = self.file(&rel, &path, &name, &meta)? {
                self.leave_out(rel, false, reason);
            }
        }
        Ok(())
    }

    fn file(
        &mut self,
        rel: &str,
        path: &Path,
        name: &str,
        meta: &std::fs::Metadata,
    ) -> Result<Option<Reason>, SyncError> {
        let (link, hidden) = disk::entry_flags(meta);
        if link {
            return Ok(Some(Reason::Link));
        }
        if let Some(reason) = file_rule(self.place.kind, name) {
            if reason == Reason::AgentInstructions {
                self.instruction(rel);
            }
            return Ok(Some(reason));
        }
        if hidden {
            return Ok(Some(Reason::Hidden));
        }
        if self.rules.ignored(path, false) {
            return Ok(Some(Reason::Ignored));
        }
        let Some(hub_path) = self.place.hub_path(rel) else {
            return Ok(Some(Reason::UnsafeName));
        };
        let text = match read_checked(self.place, rel) {
            Ok(text) => text,
            Err(NoText::Gone) => return Ok(None),
            Err(NoText::LeftOut(reason)) => return Ok(Some(reason)),
        };
        // The Hub tells paths apart without regard to case.
        if !self.taken.insert(hub_path.to_lowercase()) {
            return Ok(Some(Reason::UnsafeName));
        }
        if self.out.files.len() == MAX_FILES {
            return Err(SyncError::new(
                "too_many_files",
                format!("more than {MAX_FILES} files: choose a smaller folder"),
            ));
        }
        self.out.files.push(LocalFile {
            rel: rel.to_owned(),
            path: hub_path,
            sha256: sha256_hex(text.as_bytes()),
            size: text.len(),
        });
        Ok(None)
    }
}

fn child(rel: &str, name: &str) -> String {
    if rel.is_empty() {
        name.to_owned()
    } else {
        format!("{rel}/{name}")
    }
}

/// The text of one file after every check on its content; used when listing
/// and once more right before the text is sent.
pub fn read_checked(place: &Place, rel: &str) -> Result<String, NoText> {
    let text = disk::read_text(&place.root, rel, MAX_DOCUMENT_BYTES)?;
    match content_rule(&text) {
        Some(reason) => Err(NoText::LeftOut(reason)),
        None => Ok(text),
    }
}

/// Whether `rel` may still be sent, decided again from the disk alone: the
/// folders above it, the ignore rules, its name and its content. Returns the
/// text that was checked.
pub fn recheck(place: &Place, rel: &str) -> Result<Result<String, NoText>, SyncError> {
    let mut rules = Rules::at(place)?;
    rules.enter(&place.root)?;
    let inside = place.folder.is_empty()
        || rel
            .strip_prefix(place.folder.as_str())
            .is_some_and(|rest| rest.starts_with('/'));
    let parts: Vec<&str> = rel.split('/').collect();
    let Some((name, folders)) = parts.split_last().filter(|_| inside) else {
        return Ok(Err(NoText::LeftOut(Reason::OtherType)));
    };
    let walk = Walk {
        place,
        rules,
        out: Scan::default(),
        visited: 0,
        taken: BTreeSet::new(),
    };
    walk.recheck(folders, name, rel)
}

impl Walk<'_> {
    fn recheck(
        mut self,
        folders: &[&str],
        name: &str,
        rel: &str,
    ) -> Result<Result<String, NoText>, SyncError> {
        let mut at = String::new();
        for part in folders {
            at = child(&at, part);
            let path = disk::join(&self.place.root, &at);
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                return Ok(Err(NoText::Gone));
            };
            if let Some(reason) = self.folder_reason(&path, part, &meta) {
                return Ok(Err(NoText::LeftOut(reason)));
            }
            self.rules.enter(&path)?;
        }
        let path = disk::join(&self.place.root, rel);
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            return Ok(Err(NoText::Gone));
        };
        let (link, hidden) = disk::entry_flags(&meta);
        let reason = if link {
            Some(Reason::Link)
        } else if let Some(reason) = file_rule(self.place.kind, name) {
            Some(reason)
        } else if hidden {
            Some(Reason::Hidden)
        } else if self.rules.ignored(&path, false) {
            Some(Reason::Ignored)
        } else {
            None
        };
        Ok(match reason {
            Some(reason) => Err(NoText::LeftOut(reason)),
            None => read_checked(self.place, rel),
        })
    }
}
