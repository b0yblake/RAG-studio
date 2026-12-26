//! What Git says about a folder, without changing or running anything of
//! the repository: which branch is checked out, whether an operation is in
//! progress, and whether a file is as committed.
//!
//! `HEAD` and the refs are read as files. Only the list of committed files
//! comes from the `git` program (`ls-tree`), which runs no hook, no filter
//! and no file watcher; without `git` a file is simply not marked.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use sha1::Digest as _;

/// Which version of a repository a file was sent from. No branch name: it
/// stays on the machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    /// The commit checked out, as Git names it.
    pub commit: String,
    /// Whether the file differs from that commit; `None` when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<bool>,
}

/// A working tree and where Git keeps its state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    /// The folder that holds `.git`.
    pub top: PathBuf,
    /// State of this working tree (`HEAD`, a merge in progress).
    git_dir: PathBuf,
    /// Refs and objects, shared between working trees.
    common_dir: PathBuf,
}

/// What is checked out right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    /// `refs/heads/...`, or `None` for a detached `HEAD`.
    pub branch: Option<String>,
    /// `None` before the first commit.
    pub commit: Option<String>,
    /// A merge, rebase or another command is in the middle of its work.
    pub busy: bool,
    /// When Git last wrote its index. Switching a branch writes the files,
    /// then the index, and `HEAD` last: for a moment the files are of the
    /// new branch while `HEAD` still names the old one, with no lock left.
    /// A fresh index therefore means "wait".
    pub index: Option<SystemTime>,
}

const SMALL: u64 = 64 * 1024;
/// Files that exist while a command has not finished.
const IN_PROGRESS: &[&str] = &[
    "index.lock",
    "HEAD.lock",
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "BISECT_LOG",
    "rebase-merge",
    "rebase-apply",
];

fn small_text(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > SMALL {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

fn object_id(text: &str) -> Option<String> {
    let text = text.trim();
    (matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| text.to_ascii_lowercase())
}

impl Repo {
    /// The repository `dir` belongs to, looking upwards.
    pub fn find(dir: &Path) -> Option<Self> {
        dir.ancestors().find_map(|top| {
            let dot_git = top.join(".git");
            let git_dir = if dot_git.is_dir() {
                dot_git
            } else {
                // A linked working tree or a submodule: `gitdir: <path>`.
                let text = small_text(&dot_git)?;
                top.join(text.trim().strip_prefix("gitdir:")?.trim())
            };
            if !git_dir.join("HEAD").is_file() {
                return None;
            }
            let common_dir = match small_text(&git_dir.join("commondir")) {
                Some(rel) => git_dir.join(rel.trim()),
                None => git_dir.clone(),
            };
            Some(Self {
                top: top.to_path_buf(),
                git_dir,
                common_dir,
            })
        })
    }

    /// Where this working tree keeps its `HEAD`.
    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    /// Ignore rules kept in this clone only.
    pub fn exclude_file(&self) -> PathBuf {
        self.common_dir.join("info").join("exclude")
    }

    /// What is checked out. An error when Git keeps it in a way this does
    /// not read; the caller then holds back instead of guessing.
    pub fn checkout(&self) -> Result<Checkout, String> {
        let busy = IN_PROGRESS
            .iter()
            .any(|name| self.git_dir.join(name).exists());
        let index = std::fs::metadata(self.git_dir.join("index"))
            .and_then(|meta| meta.modified())
            .ok();
        let head = small_text(&self.git_dir.join("HEAD")).ok_or("cannot read HEAD")?;
        let head = head.trim();
        let Some(branch) = head.strip_prefix("ref:").map(str::trim) else {
            let commit = object_id(head).ok_or("unreadable HEAD")?;
            return Ok(Checkout {
                branch: None,
                commit: Some(commit),
                busy,
                index,
            });
        };
        // The "reftable" storage leaves this placeholder in HEAD.
        if !branch.starts_with("refs/heads/") || branch == "refs/heads/.invalid" {
            return Err("this repository keeps its branches in a way that is not supported".into());
        }
        Ok(Checkout {
            commit: self.resolve(branch),
            branch: Some(branch.to_owned()),
            busy,
            index,
        })
    }

    fn resolve(&self, branch: &str) -> Option<String> {
        for dir in [&self.git_dir, &self.common_dir] {
            if let Some(id) =
                small_text(&crate::disk::join(dir, branch)).and_then(|text| object_id(&text))
            {
                return Some(id);
            }
        }
        // `packed-refs` may be large in an old repository.
        let packed = std::fs::read_to_string(self.common_dir.join("packed-refs")).ok()?;
        packed.lines().find_map(|line| {
            let (id, name) = line.split_once(' ')?;
            (name.trim() == branch).then(|| object_id(id)).flatten()
        })
    }

    /// The committed files under `folder` (relative to the top, `/`
    /// separated, empty for all): path and blob id. `None` without a usable
    /// `git`.
    pub fn committed(&self, commit: &str, folder: &str) -> Option<Committed> {
        let commit = object_id(commit)?;
        let mut command = std::process::Command::new("git");
        command
            .arg("--no-pager")
            .arg("--literal-pathspecs")
            .args(["-c", "core.fsmonitor=false"])
            .arg("--git-dir")
            .arg(crate::disk::shown(&self.git_dir))
            .args(["ls-tree", "-r", "-z", "--full-tree", &commit])
            .env("GIT_OPTIONAL_LOCKS", "0")
            // A partial clone must not fetch anything for this.
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        if !folder.is_empty() {
            command.arg("--").arg(folder);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let output = command.output().ok()?;
        if !output.status.success() {
            return None;
        }
        let mut blobs = HashMap::new();
        for entry in output.stdout.split(|b| *b == 0) {
            let Ok(entry) = std::str::from_utf8(entry) else {
                continue;
            };
            // `<mode> blob <id>\t<path>`
            let Some((meta, path)) = entry.split_once('\t') else {
                continue;
            };
            let mut parts = meta.split(' ');
            if let (Some(_), Some("blob"), Some(id)) = (parts.next(), parts.next(), parts.next()) {
                blobs.insert(path.to_owned(), id.to_owned());
            }
        }
        Some(Committed { commit, blobs })
    }
}

/// The files of one commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Committed {
    commit: String,
    blobs: HashMap<String, String>,
}

impl Committed {
    pub fn commit(&self) -> &str {
        &self.commit
    }

    /// Whether `text` at `path` differs from the commit. Git may have
    /// turned CRLF into LF when it stored the file; both forms count.
    pub fn modified(&self, path: &str, text: &str) -> bool {
        let Some(stored) = self.blobs.get(path) else {
            return true;
        };
        let same = |text: &str| blob_id(text.as_bytes(), stored.len()) == *stored;
        !(same(text) || (text.contains("\r\n") && same(&text.replace("\r\n", "\n"))))
    }
}

/// Git's id of a file: SHA-1, or SHA-256 in a repository made that way.
fn blob_id(bytes: &[u8], length: usize) -> String {
    let header = format!("blob {}\0", bytes.len());
    let hex = |digest: &[u8]| {
        digest
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    if length == 64 {
        let mut hash = sha2::Sha256::new();
        hash.update(header.as_bytes());
        hash.update(bytes);
        hex(&hash.finalize())
    } else {
        let mut hash = sha1::Sha1::new();
        hash.update(header.as_bytes());
        hash.update(bytes);
        hex(&hash.finalize())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, text).expect("write");
    }

    const C1: &str = "1111111111111111111111111111111111111111";
    const C2: &str = "2222222222222222222222222222222222222222";

    #[test]
    fn the_branch_is_read_from_files_loose_or_packed() {
        let dir = tempfile::tempdir().expect("tmp");
        let top = dir.path();
        assert_eq!(Repo::find(&top.join("src")), None);
        write(top.join(".git/HEAD"), "ref: refs/heads/feature/x\n");
        std::fs::create_dir_all(top.join("src/deep")).expect("mkdir");
        let repo = Repo::find(&top.join("src/deep")).expect("repo");
        assert_eq!(repo.top, top);
        // Before the first commit.
        assert_eq!(
            repo.checkout().expect("checkout"),
            Checkout {
                branch: Some("refs/heads/feature/x".into()),
                commit: None,
                busy: false,
                index: None
            }
        );
        write(
            top.join(".git/packed-refs"),
            &format!(
                "# pack-refs with: peeled\n{C2} refs/heads/feature/x-long\n{C1} refs/heads/feature/x\n^{C2}\n"
            ),
        );
        assert_eq!(repo.checkout().expect("packed").commit.as_deref(), Some(C1));
        write(top.join(".git/refs/heads/feature/x"), &format!("{C2}\n"));
        assert_eq!(repo.checkout().expect("loose").commit.as_deref(), Some(C2));
        write(top.join(".git/HEAD"), &format!("{C1}\n"));
        let detached = repo.checkout().expect("detached");
        assert_eq!(
            (detached.branch, detached.commit.as_deref()),
            (None, Some(C1))
        );
        for name in ["index.lock", "MERGE_HEAD", "rebase-merge/done"] {
            let path = top.join(".git").join(name);
            write(path.clone(), "");
            assert!(repo.checkout().expect("busy").busy, "{name}");
            std::fs::remove_file(path).expect("rm");
            let _ = std::fs::remove_dir(top.join(".git/rebase-merge"));
            assert!(!repo.checkout().expect("free").busy, "{name}");
        }
        write(top.join(".git/HEAD"), "ref: refs/heads/.invalid\n");
        assert!(repo.checkout().is_err(), "reftable is not guessed");
    }

    #[test]
    fn a_linked_working_tree_has_its_own_head_and_shared_branches() {
        let dir = tempfile::tempdir().expect("tmp");
        let main = dir.path().join("main");
        let tree = dir.path().join("tree");
        write(main.join(".git/HEAD"), "ref: refs/heads/main\n");
        write(main.join(".git/refs/heads/main"), C1);
        write(main.join(".git/refs/heads/other"), C2);
        write(
            main.join(".git/worktrees/tree/HEAD"),
            "ref: refs/heads/other\n",
        );
        write(main.join(".git/worktrees/tree/commondir"), "../..\n");
        write(
            tree.join(".git"),
            &format!("gitdir: {}\n", main.join(".git/worktrees/tree").display()),
        );
        let repo = Repo::find(&tree).expect("repo");
        assert_eq!(repo.top, tree);
        let checkout = repo.checkout().expect("checkout");
        assert_eq!(checkout.branch.as_deref(), Some("refs/heads/other"));
        assert_eq!(checkout.commit.as_deref(), Some(C2));
    }

    #[test]
    fn blob_ids_are_those_of_git() {
        // `git hash-object` of "hello\n".
        assert_eq!(
            blob_id(b"hello\n", 40),
            "ce013625030ba8dba906f756967f9e9ca394464a"
        );
        let committed = Committed {
            commit: C1.into(),
            blobs: HashMap::from([(
                "a.md".to_owned(),
                "ce013625030ba8dba906f756967f9e9ca394464a".to_owned(),
            )]),
        };
        assert!(!committed.modified("a.md", "hello\n"));
        assert!(!committed.modified("a.md", "hello\r\n"), "autocrlf");
        assert!(committed.modified("a.md", "hello!\n"));
        assert!(committed.modified("b.md", "hello\n"), "not committed");
    }
}
