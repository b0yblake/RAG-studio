//! Noticing that a source changed. Only a hint: every pass lists the whole
//! folder again, so a lost, merged or misleading event costs time and
//! nothing else.

use std::path::{Path, PathBuf};

use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};

use crate::place::Place;
use crate::rules::folder_rule;

/// Watches the folder that is read and which branch is checked out, until
/// dropped.
pub struct Watch {
    _watcher: RecommendedWatcher,
}

/// Whether an event about `path` can matter: not below a folder that is
/// never entered, and of the repository's own files only `HEAD` (another
/// branch) and the index (a commit).
fn matters(read: &Path, git_dir: Option<&Path>, path: &Path) -> bool {
    if let Some(git_dir) = git_dir
        && let Ok(rel) = path.strip_prefix(git_dir)
    {
        return rel == Path::new("HEAD") || rel == Path::new("index");
    }
    let Ok(rel) = path.strip_prefix(read) else {
        // An event that does not say where.
        return true;
    };
    let names: Vec<_> = rel
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect();
    let Some((name, folders)) = names.split_last() else {
        return true;
    };
    folders.iter().all(|folder| folder_rule(folder).is_none())
        && (name == ".gitignore" || folder_rule(name).is_none())
}

impl Watch {
    /// `None` when the folder cannot be watched (not there, or a drive that
    /// reports nothing); the regular look at the folder still happens.
    pub fn start(place: &Place, changed: impl Fn() + Send + 'static) -> Option<Self> {
        let read = place.read_folder();
        let git_dir: Option<PathBuf> = place
            .repo
            .as_ref()
            .and_then(|repo| std::fs::canonicalize(repo.git_dir()).ok());
        let (read_folder, git) = (read.clone(), git_dir.clone());
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let relevant = match &event {
                    // The system lost count: anything may have changed.
                    Err(_) => true,
                    Ok(event) => {
                        event.need_rescan()
                            || event.paths.is_empty()
                            || event
                                .paths
                                .iter()
                                .any(|path| matters(&read_folder, git.as_deref(), path))
                    }
                };
                if relevant {
                    changed();
                }
            })
            .ok()?;
        let folder = watcher.watch(&read, RecursiveMode::Recursive);
        // Without the folder a change of branch is still worth knowing.
        let head = git_dir.map(|dir| watcher.watch(&dir, RecursiveMode::NonRecursive));
        (folder.is_ok() || matches!(head, Some(Ok(())))).then_some(Self { _watcher: watcher })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_below_folders_that_are_never_entered_are_ignored() {
        let read = Path::new("/repo");
        let git = Path::new("/repo/.git");
        let matters = |path: &str| matters(read, Some(git), Path::new(path));
        for path in [
            "/repo/src/a.ts",
            "/repo",
            "/repo/src",
            "/repo/src/.gitignore",
            "/repo/.git/HEAD",
            "/repo/.git/index",
            "/elsewhere",
        ] {
            assert!(matters(path), "{path}");
        }
        for path in [
            "/repo/node_modules/p/i.js",
            "/repo/packages/ui/dist/a.js",
            "/repo/.git/index.lock",
            "/repo/.git/objects/ab/cd",
            "/repo/.idea/x.xml",
        ] {
            assert!(!matters(path), "{path}");
        }
    }
}
