//! Where the bridge keeps its bindings on machine B.
//!
//! `%LOCALAPPDATA%\RAGStudio\bridge` (or `RAG_BRIDGE_HOME`) holds
//! `bindings.json` (which Hub, project, channel, device; no secret) and one
//! DPAPI blob per binding under `secrets\`. Files are replaced atomically
//! (write, flush, rename). An operating-system lock on a file serialises
//! token renewal between processes, so two bridges never present the same
//! refresh token (which the Hub would treat as theft and revoke the
//! binding); another one serialises every change to `bindings.json`, so a
//! renewal never drops the folders `connect` approved meanwhile. The lock
//! files are empty and stay on disk; only the lock on them counts.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::secrets;

const BINDINGS_FILE: &str = "bindings.json";
const SECRETS_DIR: &str = "secrets";
const BINDINGS_LOCK: &str = "bindings.lock";
/// How long to wait while another process holds a lock.
const LOCK_WAIT: Duration = Duration::from_secs(20);
/// How long to wait while the lock file itself cannot be opened: a virus
/// scanner may hold it for a moment, a missing permission does not go away.
const OPEN_WAIT: Duration = Duration::from_secs(5);
const LOCK_POLL: Duration = Duration::from_millis(50);

/// What a credential is for (ADR 0013). The Hub refuses one for the other.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    /// Status, search and chunks, for an AI client.
    #[default]
    Read,
    /// Drafts of approved files; the desktop app only.
    Sync,
}

impl Purpose {
    pub fn is_read(&self) -> bool {
        *self == Self::Read
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Sync => "sync",
        }
    }

    /// How the Hub's access and refresh tokens of this kind start.
    pub fn token_prefixes(self) -> (&'static str, &'static str) {
        match self {
            Self::Read => ("rgd_a_", "rgd_r_"),
            Self::Sync => ("rgu_a_", "rgu_r_"),
        }
    }
}

/// One binding as the bridge remembers it. Nothing here is secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BindingRecord {
    pub binding_id: String,
    /// The Hub address, `https://host[:port]`.
    pub hub: String,
    pub project_id: String,
    /// The project's name at the last pairing or renewal, to show a person.
    /// Never used to choose a project: that is `project_id` alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    pub channel: String,
    #[serde(default, skip_serializing_if = "Purpose::is_read")]
    pub purpose: Purpose,
    pub device_name: String,
    pub device_label: String,
    /// A PEM file of trusted roots, when the Hub's CA is not in the
    /// Windows store.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_file: Option<String>,
    /// Address to connect to instead of resolving the Hub's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolve: Option<String>,
    pub access_expires_at: String,
    pub refresh_expires_at: String,
    /// Folders (canonical paths) the person approved for this binding with
    /// `rag-bridge connect`: `rag-mcp` serves a host only from inside one
    /// (L06-T01). Local to this machine; never sent to the Hub.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roots: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct BindingsFile {
    version: u32,
    bindings: Vec<BindingRecord>,
}

/// The device's tokens. Wiped from memory when dropped; never printed.
pub struct Secrets {
    pub access_token: Zeroizing<String>,
    pub refresh_token: Zeroizing<String>,
}

impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secrets(redacted)")
    }
}

#[derive(Serialize, Deserialize)]
struct SecretsWire {
    access_token: String,
    refresh_token: String,
}

/// A binding id names a file: only UUID characters are accepted.
pub fn valid_binding_id(id: &str) -> bool {
    id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

pub struct Home {
    dir: PathBuf,
}

/// An exclusive operating-system lock, released when dropped. Windows also
/// releases it when the process ends, however it ends.
#[derive(Debug)]
pub struct Lock {
    file: File,
}

impl Drop for Lock {
    fn drop(&mut self) {
        // Closing the file releases the lock too, but possibly later.
        let _ = self.file.unlock();
    }
}

/// Replaces a file as a whole: write beside it, flush, rename.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension(format!(
        "tmp-{}",
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let written = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&tmp);
        return Err(format!("cannot write {}: {error}", path.display()));
    }
    Ok(())
}

impl Home {
    /// `RAG_BRIDGE_HOME`, else `%LOCALAPPDATA%\RAGStudio\bridge`.
    pub fn locate() -> Result<Self, String> {
        if let Some(dir) = std::env::var_os("RAG_BRIDGE_HOME").filter(|v| !v.is_empty()) {
            return Ok(Self::at(PathBuf::from(dir)));
        }
        let base = std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .ok_or("LOCALAPPDATA is not set; set RAG_BRIDGE_HOME")?;
        Ok(Self::at(
            PathBuf::from(base).join("RAGStudio").join("bridge"),
        ))
    }

    pub fn at(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn secrets_dir(&self) -> PathBuf {
        self.dir.join(SECRETS_DIR)
    }

    fn secret_path(&self, binding_id: &str) -> Result<PathBuf, String> {
        if !valid_binding_id(binding_id) {
            return Err("bad binding id".into());
        }
        Ok(self.secrets_dir().join(format!("{binding_id}.dpapi")))
    }

    pub fn load(&self) -> Result<Vec<BindingRecord>, String> {
        let path = self.dir.join(BINDINGS_FILE);
        match fs::read(&path) {
            Ok(bytes) => {
                let file: BindingsFile = serde_json::from_slice(&bytes)
                    .map_err(|error| format!("{} is damaged: {error}", path.display()))?;
                Ok(file
                    .bindings
                    .into_iter()
                    .filter(|b| valid_binding_id(&b.binding_id))
                    .collect())
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(format!("cannot read {}: {error}", path.display())),
        }
    }

    pub fn save(&self, bindings: &[BindingRecord]) -> Result<(), String> {
        fs::create_dir_all(&self.dir)
            .map_err(|error| format!("cannot create {}: {error}", self.dir.display()))?;
        let file = BindingsFile {
            version: 1,
            bindings: bindings.to_vec(),
        };
        let json = serde_json::to_vec_pretty(&file).map_err(|error| error.to_string())?;
        write_atomic(&self.dir.join(BINDINGS_FILE), &json)
    }

    /// Reads, changes and writes `bindings.json` under its own lock, so two
    /// processes (a renewal, `pair`, `connect`) never lose each other's
    /// change.
    fn modify<T>(
        &self,
        change: impl FnOnce(&mut Vec<BindingRecord>) -> Result<T, String>,
    ) -> Result<T, String> {
        fs::create_dir_all(&self.dir)
            .map_err(|error| format!("cannot create {}: {error}", self.dir.display()))?;
        let _lock = acquire(
            self.dir.join(BINDINGS_LOCK),
            "another rag-bridge is writing the bindings; try again",
            LOCK_WAIT,
        )?;
        let mut all = self.load()?;
        let out = change(&mut all)?;
        self.save(&all)?;
        Ok(out)
    }

    /// Adds or replaces one record.
    pub fn upsert(&self, record: &BindingRecord) -> Result<(), String> {
        self.modify(|all| {
            all.retain(|b| b.binding_id != record.binding_id);
            all.push(record.clone());
            Ok(())
        })
    }

    /// Changes one stored record in place; `Ok(None)` when it is not stored
    /// (any more). Fields the change leaves alone keep what is on disk.
    pub fn update<T>(
        &self,
        binding_id: &str,
        change: impl FnOnce(&mut BindingRecord) -> T,
    ) -> Result<Option<T>, String> {
        self.modify(|all| {
            Ok(all
                .iter_mut()
                .find(|b| b.binding_id == binding_id)
                .map(change))
        })
    }

    pub fn write_secrets(&self, binding_id: &str, secrets: &Secrets) -> Result<(), String> {
        let path = self.secret_path(binding_id)?;
        fs::create_dir_all(self.secrets_dir())
            .map_err(|error| format!("cannot create the secrets folder: {error}"))?;
        let plain = Zeroizing::new(
            serde_json::to_vec(&SecretsWire {
                access_token: secrets.access_token.to_string(),
                refresh_token: secrets.refresh_token.to_string(),
            })
            .map_err(|error| error.to_string())?,
        );
        let sealed = secrets::protect(&plain, binding_id.as_bytes())?;
        write_atomic(&path, &sealed)
    }

    pub fn read_secrets(&self, binding_id: &str) -> Result<Secrets, String> {
        let path = self.secret_path(binding_id)?;
        let sealed = fs::read(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                "no stored credential for this binding: pair again".to_owned()
            } else {
                format!("cannot read the stored credential: {error}")
            }
        })?;
        let plain = Zeroizing::new(secrets::unprotect(&sealed, binding_id.as_bytes())?);
        let wire: SecretsWire = serde_json::from_slice(&plain)
            .map_err(|_| "the stored credential is damaged: pair again".to_owned())?;
        Ok(Secrets {
            access_token: Zeroizing::new(wire.access_token),
            refresh_token: Zeroizing::new(wire.refresh_token),
        })
    }

    /// Forgets a binding on this machine (the Hub revokes from the Web).
    pub fn remove(&self, binding_id: &str) -> Result<bool, String> {
        let path = self.secret_path(binding_id)?;
        let known = self.modify(|all| {
            let before = all.len();
            all.retain(|b| b.binding_id != binding_id);
            Ok(all.len() != before)
        })?;
        // Empty, and useless without the credential. A process still holding
        // it keeps its lock; one that waits finds no credential to renew.
        let _ = fs::remove_file(self.secrets_dir().join(format!("{binding_id}.lock")));
        match fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(known),
            Err(error) => Err(format!("cannot remove the stored credential: {error}")),
        }
    }

    /// Waits for the renewal lock of one binding.
    pub fn lock(&self, binding_id: &str) -> Result<Lock, String> {
        if !valid_binding_id(binding_id) {
            return Err("bad binding id".into());
        }
        fs::create_dir_all(self.secrets_dir())
            .map_err(|error| format!("cannot create the secrets folder: {error}"))?;
        acquire(
            self.secrets_dir().join(format!("{binding_id}.lock")),
            "another rag-bridge is renewing this credential; try again",
            LOCK_WAIT,
        )
    }
}

/// Whether another program keeps the file from being opened right now:
/// access denied (also a file being deleted), sharing or lock violation.
fn held_elsewhere(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::PermissionDenied
        || (cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33)))
}

/// Locks the file at `path`, creating it when missing, and waits at most
/// `wait` for another holder. The file is never deleted: creating and
/// deleting it as the lock made a waiting process fail with "access denied"
/// while a deletion was in progress (V07), and needed a guess about which
/// lock a dead process had left behind.
fn acquire(path: PathBuf, busy: &str, wait: Duration) -> Result<Lock, String> {
    let started = Instant::now();
    loop {
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
        {
            Ok(file) => match file.try_lock() {
                Ok(()) => return Ok(Lock { file }),
                Err(TryLockError::WouldBlock) => {
                    if started.elapsed() >= wait {
                        return Err(busy.to_owned());
                    }
                }
                Err(TryLockError::Error(error)) => {
                    return Err(format!("cannot take the lock: {error}"));
                }
            },
            Err(error) if held_elsewhere(&error) && started.elapsed() < OPEN_WAIT.min(wait) => {}
            Err(error) => return Err(format!("cannot take the lock: {error}")),
        }
        std::thread::sleep(LOCK_POLL);
    }
}

// --------------------------------------------------------------- roots ----

/// The canonical form of a folder, as stored in [`BindingRecord::roots`]:
/// links and `..` resolved, without the `\\?\` prefix. The folder must
/// exist.
pub fn canonical_dir(dir: &Path) -> Result<String, String> {
    let full = fs::canonicalize(dir)
        .map_err(|error| format!("cannot open the folder {}: {error}", dir.display()))?;
    if !full.is_dir() {
        return Err(format!("{} is not a folder", dir.display()));
    }
    let text = full.to_string_lossy().into_owned();
    Ok(if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(local) = text.strip_prefix(r"\\?\") {
        local.to_owned()
    } else {
        text
    })
}

/// Whether `dir` is `root` or inside it, both canonical (whole path
/// components; case-insensitive on Windows).
pub fn root_covers(root: &str, dir: &str) -> bool {
    let parts = |path: &str| -> Vec<String> {
        Path::new(path)
            .components()
            .map(|c| {
                let text = c.as_os_str().to_string_lossy().into_owned();
                if cfg!(windows) {
                    text.to_lowercase()
                } else {
                    text
                }
            })
            .collect()
    };
    let (root, dir) = (parts(root), parts(dir));
    !root.is_empty() && dir.len() >= root.len() && dir[..root.len()] == root[..]
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0b9c7c43-3f37-4a57-9a6b-0d3c3f1c2a11";

    fn record() -> BindingRecord {
        BindingRecord {
            binding_id: ID.into(),
            hub: "https://hub.lab.internal:8443".into(),
            project_id: "p1".into(),
            project_name: None,
            channel: "internal".into(),
            purpose: Purpose::Read,
            device_name: "B-PC".into(),
            device_label: "Laptop B".into(),
            ca_file: None,
            resolve: None,
            access_expires_at: "2026-12-19T11:00:00Z".into(),
            refresh_expires_at: "2027-01-18T10:00:00Z".into(),
            roots: Vec::new(),
        }
    }

    #[test]
    fn an_update_changes_only_what_it_touches_and_keeps_other_writers_roots() {
        let dir = tempfile::tempdir().expect("tmp");
        let home = Home::at(dir.path().to_path_buf());
        home.upsert(&record()).expect("save");
        // A session read the record before `connect` approved a folder...
        let stale = home.load().expect("load").remove(0);
        home.update(ID, |r| r.roots.push(r"D:\repo".into()))
            .expect("approve");
        // ...and renews afterwards: the folder must survive.
        assert_eq!(
            home.update(ID, |r| r.access_expires_at = "later".into())
                .expect("renew"),
            Some(())
        );
        let now = home.load().expect("load").remove(0);
        assert_eq!(now.roots, vec![r"D:\repo".to_owned()]);
        assert_eq!(now.access_expires_at, "later");
        assert_ne!(now, stale);
        assert_eq!(home.update("missing", |_| ()).expect("none"), None);
        // An old bindings.json without `roots` still reads, and an empty
        // list is not written.
        let json =
            String::from_utf8(fs::read(dir.path().join(BINDINGS_FILE)).expect("f")).expect("utf8");
        assert!(json.contains("roots"));
        home.update(ID, |r| r.roots.clear()).expect("clear");
        let json =
            String::from_utf8(fs::read(dir.path().join(BINDINGS_FILE)).expect("f")).expect("utf8");
        assert!(!json.contains("roots"));
        // Nobody holds the lock once a change is written.
        drop(acquire(dir.path().join(BINDINGS_LOCK), "held", Duration::ZERO).expect("free"));
    }

    #[test]
    fn roots_cover_whole_components_only() {
        let dir = tempfile::tempdir().expect("tmp");
        let repo = dir.path().join("Repo");
        fs::create_dir_all(repo.join("sub")).expect("mkdir");
        fs::create_dir_all(dir.path().join("Repo2")).expect("mkdir");
        let root = canonical_dir(&repo).expect("root");
        assert!(!root.starts_with(r"\\?\"));
        let inside = canonical_dir(&repo.join("sub").join("..").join("sub")).expect("sub");
        assert!(root_covers(&root, &root));
        assert!(root_covers(&root, &inside));
        let sibling = canonical_dir(&dir.path().join("Repo2")).expect("sibling");
        assert!(
            !root_covers(&root, &sibling),
            "prefix of a name is not a parent"
        );
        assert!(!root_covers(&inside, &root));
        assert!(!root_covers("", &root));
        if cfg!(windows) {
            assert!(root_covers(&root.to_uppercase(), &inside));
        }
        assert!(canonical_dir(&dir.path().join("missing")).is_err());
        let file = dir.path().join("f.txt");
        fs::write(&file, b"x").expect("file");
        assert!(canonical_dir(&file).is_err());
    }

    #[test]
    fn records_round_trip_and_ids_never_escape_the_folder() {
        let dir = tempfile::tempdir().expect("tmp");
        let home = Home::at(dir.path().join("bridge"));
        assert!(home.load().expect("empty").is_empty());
        home.upsert(&record()).expect("save");
        home.upsert(&record()).expect("replace");
        assert_eq!(home.load().expect("load"), vec![record()]);
        for bad in [
            "..\\..\\x",
            "../x",
            "",
            "zz9c7c43-3f37-4a57-9a6b-0d3c3f1c2a11",
        ] {
            assert!(home.secret_path(bad).is_err(), "{bad}");
            assert!(home.lock(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_renewal_lock_is_exclusive_and_released() {
        let dir = tempfile::tempdir().expect("tmp");
        let home = Home::at(dir.path().to_path_buf());
        let first = home.lock(ID).expect("lock");
        let path = dir.path().join("secrets").join(format!("{ID}.lock"));
        let short = Duration::from_millis(200);
        assert_eq!(
            acquire(path.clone(), "held", short).expect_err("held"),
            "held"
        );
        // However long the holder takes (a renewal may retry for more than a
        // minute), its lock is never taken over.
        first
            .file
            .set_modified(SystemTime::now() - Duration::from_secs(3600))
            .expect("age");
        assert_eq!(
            acquire(path.clone(), "held", short).expect_err("still held"),
            "held"
        );
        drop(first);
        drop(acquire(path.clone(), "held", Duration::ZERO).expect("released"));
        // A file left behind by a process that died, or by an older bridge,
        // is not a lock.
        assert!(path.exists());
        drop(home.lock(ID).expect("again"));
    }

    /// V07: processes that take turns quickly must only ever wait.
    #[test]
    fn a_contended_lock_never_fails_and_never_has_two_holders() {
        use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
        static HELD: AtomicBool = AtomicBool::new(false);
        static TURNS: AtomicU32 = AtomicU32::new(0);
        let dir = tempfile::tempdir().expect("tmp");
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let until = Instant::now() + Duration::from_secs(2);
                    while Instant::now() < until {
                        let lock = acquire(dir.path().join("x.lock"), "held", LOCK_WAIT)
                            .expect("only ever waits");
                        assert!(!HELD.swap(true, Ordering::SeqCst), "two holders");
                        TURNS.fetch_add(1, Ordering::SeqCst);
                        HELD.store(false, Ordering::SeqCst);
                        drop(lock);
                    }
                });
            }
        });
        assert!(TURNS.load(Ordering::SeqCst) > 100, "too few turns");
    }

    #[cfg(windows)]
    #[test]
    fn a_lock_file_another_program_holds_is_waited_for_but_not_for_ever() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().expect("tmp");
        let path = dir.path().join("x.lock");
        // Like a virus scanner: open, shared with nobody.
        let scanner = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(&path)
            .expect("scanner");
        std::thread::scope(|scope| {
            scope.spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                drop(scanner);
            });
            drop(acquire(path.clone(), "held", LOCK_WAIT).expect("after the scan"));
        });
        // A folder in its place is refused with "access denied", for good.
        let folder = dir.path().join("folder.lock");
        fs::create_dir(&folder).expect("mkdir");
        let started = Instant::now();
        let refused = acquire(folder, "held", Duration::from_millis(200)).expect_err("a folder");
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "waited too long"
        );
        assert!(refused.starts_with("cannot take the lock: "), "{refused}");
    }

    /// The child half of the next test; does nothing on its own.
    #[test]
    fn lock_holder_child() {
        if let Some(path) = std::env::var_os("RAG_TEST_HOLD_LOCK") {
            let _lock = acquire(PathBuf::from(path), "held", LOCK_WAIT).expect("child lock");
            println!("holding");
            std::thread::sleep(Duration::from_secs(60));
        }
    }

    #[test]
    fn a_killed_process_leaves_no_lock_behind() {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};
        let dir = tempfile::tempdir().expect("tmp");
        let path = dir.path().join("x.lock");
        let mut child = Command::new(std::env::current_exe().expect("exe"))
            .args([
                "--exact",
                "store::tests::lock_holder_child",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("RAG_TEST_HOLD_LOCK", &path)
            .stdout(Stdio::piped())
            .spawn()
            .expect("child");
        let out = BufReader::new(child.stdout.take().expect("stdout"));
        let holding = out
            .lines()
            .map_while(Result::ok)
            .any(|line| line.contains("holding"));
        let while_held = acquire(path.clone(), "held", Duration::from_millis(200));
        child.kill().expect("kill");
        child.wait().expect("wait");
        assert!(holding, "the child never took the lock");
        assert_eq!(while_held.expect_err("held by the child"), "held");
        let started = Instant::now();
        drop(acquire(path, "held", LOCK_WAIT).expect("released by the system"));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[cfg(windows)]
    #[test]
    fn secrets_are_stored_sealed_and_read_back() {
        let dir = tempfile::tempdir().expect("tmp");
        let home = Home::at(dir.path().to_path_buf());
        let access = format!("rgd_a_{}", "a1".repeat(32));
        let refresh = format!("rgd_r_{}", "b2".repeat(32));
        home.write_secrets(
            ID,
            &Secrets {
                access_token: Zeroizing::new(access.clone()),
                refresh_token: Zeroizing::new(refresh.clone()),
            },
        )
        .expect("write");
        let blob = fs::read(dir.path().join("secrets").join(format!("{ID}.dpapi"))).expect("blob");
        assert!(blob.starts_with(&secrets::DPAPI_HEADER));
        for needle in [
            access.as_bytes(),
            refresh.as_bytes(),
            b"rgd_",
            b"access_token",
        ] {
            assert!(!blob.windows(needle.len()).any(|w| w == needle));
        }
        let back = home.read_secrets(ID).expect("read");
        assert_eq!(
            (back.access_token.as_str(), back.refresh_token.as_str()),
            (access.as_str(), refresh.as_str())
        );
        assert!(format!("{back:?}").contains("redacted"));
        assert!(home.remove(ID).expect("remove"));
        assert!(home.read_secrets(ID).is_err());
    }
}
