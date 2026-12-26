//! Where a source reads and where its files go on the Hub.

use std::path::{Path, PathBuf};

use crate::SyncError;
use crate::disk::{join, real_folder, shown};
use crate::git::Repo;
use crate::rules::{DOCS_FOLDER, SourceKind, hub_path};

/// The folder a person chose, resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub kind: SourceKind,
    /// Real path that relative names start from: the chosen folder, or the
    /// top of its repository for code, so that a path on the Hub reads like
    /// the path in the repository.
    pub root: PathBuf,
    /// The part of `root` that is read (`docs/rag`, `src`), `/` separated;
    /// empty for all of it.
    pub folder: String,
    /// Where the files go on the Hub, without a slash at either end.
    pub prefix: String,
    pub repo: Option<Repo>,
}

/// A name the Hub accepts, made from a folder's name.
fn plain(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let name = name.trim_matches(['.', '-']);
    if name.is_empty() {
        "source".into()
    } else {
        name.to_owned()
    }
}

/// The path of a file on the Hub: what is under `docs/rag` for documents,
/// the path in the repository for code.
pub fn target_path(kind: SourceKind, prefix: &str, rel: &str) -> Option<String> {
    let rel = match kind {
        SourceKind::Docs => rel.strip_prefix(DOCS_FOLDER)?.strip_prefix('/')?,
        SourceKind::Code => rel,
    };
    hub_path(prefix, rel)
}

impl Place {
    /// Resolves what the person picked. `prefix` replaces the suggestion.
    pub fn choose(
        kind: SourceKind,
        picked: &Path,
        prefix: Option<&str>,
    ) -> Result<Self, SyncError> {
        let picked =
            real_folder(picked).map_err(|message| SyncError::new("folder_missing", message))?;
        let home =
            std::env::var_os("USERPROFILE").and_then(|dir| real_folder(Path::new(&dir)).ok());
        if picked.parent().is_none() || home.as_ref() == Some(&picked) {
            return Err(SyncError::new(
                "folder_too_broad",
                "choose the folder of one project, not a drive or your whole profile",
            ));
        }
        let repo = Repo::find(&picked);
        let (root, folder) = match (kind, &repo) {
            (SourceKind::Docs, _) => (picked, DOCS_FOLDER.to_owned()),
            (SourceKind::Code, Some(repo)) => {
                let inside: Vec<String> = picked
                    .strip_prefix(&repo.top)
                    .map_err(|error| SyncError::new("folder_missing", error.to_string()))?
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy().into_owned())
                    .collect();
                (repo.top.clone(), inside.join("/"))
            }
            (SourceKind::Code, None) => (picked, String::new()),
        };
        if kind == SourceKind::Docs && !join(&root, &folder).is_dir() {
            return Err(SyncError::new(
                "no_docs_folder",
                format!("{} has no {DOCS_FOLDER} folder", shown(&root)),
            ));
        }
        let name = root
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let prefix = match (prefix.map(str::trim), kind) {
            (Some(prefix), _) => prefix.trim_matches('/').to_owned(),
            (None, SourceKind::Docs) => String::new(),
            (None, SourceKind::Code) => format!("code/{}", plain(&name)),
        };
        // Any file name will do to test the prefix.
        if hub_path(&prefix, "a.md").is_none() {
            return Err(SyncError::new(
                "bad_prefix",
                "the Hub cannot name documents under this prefix",
            ));
        }
        Ok(Self {
            kind,
            root,
            folder,
            prefix,
            repo,
        })
    }

    /// A place chosen earlier, as it is now. The folder must still be the
    /// real one it was: a link put in its place is another folder.
    pub fn reopen(
        kind: SourceKind,
        root: &str,
        folder: &str,
        prefix: &str,
    ) -> Result<Self, SyncError> {
        let real = real_folder(Path::new(root))
            .map_err(|message| SyncError::new("folder_missing", message))?;
        if shown(&real) != root {
            return Err(SyncError::new(
                "folder_moved",
                format!("{root} is {} now", shown(&real)),
            ));
        }
        Ok(Self {
            repo: Repo::find(&real),
            root: real,
            kind,
            folder: folder.to_owned(),
            prefix: prefix.to_owned(),
        })
    }

    /// The folder that is read.
    pub fn read_folder(&self) -> PathBuf {
        join(&self.root, &self.folder)
    }

    pub fn hub_path(&self, rel: &str) -> Option<String> {
        target_path(self.kind, &self.prefix, rel)
    }

    /// The path Git uses for a file of this place.
    pub fn repo_path(&self, rel: &str) -> Option<String> {
        let top = &self.repo.as_ref()?.top;
        let inside = self.root.strip_prefix(top).ok()?;
        let mut path: Vec<String> = inside
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect();
        path.push(rel.to_owned());
        Some(path.join("/"))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn code_paths_start_at_the_top_of_the_repository() {
        let dir = tempfile::tempdir().expect("tmp");
        let repo = dir.path().join("Kho mã & thử");
        std::fs::create_dir_all(repo.join(".git")).expect("mkdir");
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/main\n").expect("head");
        std::fs::create_dir_all(repo.join("packages/ui/src")).expect("mkdir");
        let place = Place::choose(SourceKind::Code, &repo.join("packages/ui"), None).expect("ok");
        assert_eq!(place.folder, "packages/ui");
        assert_eq!(place.root, real_folder(&repo).expect("top"));
        assert_eq!(place.prefix, "code/Kho-mã---thử");
        assert_eq!(
            place.hub_path("packages/ui/src/a.ts").as_deref(),
            Some("code/Kho-mã---thử/packages/ui/src/a.ts")
        );
        assert_eq!(
            place.repo_path("packages/ui/src/a.ts").as_deref(),
            Some("packages/ui/src/a.ts")
        );
        // Documents in a part of the repository keep that part for Git only.
        std::fs::create_dir_all(repo.join("packages/ui/docs/rag/a")).expect("mkdir");
        let docs =
            Place::choose(SourceKind::Docs, &repo.join("packages/ui"), Some("ui/")).expect("ok");
        assert_eq!(
            docs.hub_path("docs/rag/a/b.md").as_deref(),
            Some("ui/a/b.md")
        );
        assert_eq!(docs.hub_path("docs/other.md"), None);
        assert_eq!(
            docs.repo_path("docs/rag/a/b.md").as_deref(),
            Some("packages/ui/docs/rag/a/b.md")
        );
    }

    #[test]
    fn a_place_must_be_one_project_with_a_prefix_the_hub_can_name() {
        let dir = tempfile::tempdir().expect("tmp");
        let code = |picked: &Path, prefix| {
            Place::choose(SourceKind::Code, picked, prefix).map_err(|error| error.code)
        };
        assert_eq!(code(&dir.path().join("none"), None), Err("folder_missing"));
        assert_eq!(code(Path::new("C:\\"), None), Err("folder_too_broad"));
        assert_eq!(code(dir.path(), Some("../up")), Err("bad_prefix"));
        assert_eq!(code(dir.path(), Some("C:/x")), Err("bad_prefix"));
        assert!(code(dir.path(), Some("mã nguồn/app")).is_ok());
        assert_eq!(
            Place::choose(SourceKind::Docs, dir.path(), None).map_err(|error| error.code),
            Err("no_docs_folder")
        );
    }
}
