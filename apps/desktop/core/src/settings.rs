//! `settings.json` of the desktop app: the Hubs the person trusts, whether
//! closing the window keeps the app in the tray, and the name each folder
//! was registered under. No secret, no document, no project content.
//!
//! `%LOCALAPPDATA%\RAGStudio\desktop` (or `RAG_DESKTOP_HOME`). A CA file is
//! copied in when a Hub is trusted, so that changing or deleting the
//! downloaded file later changes nothing.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use rag_bridge::http::{pem_fingerprints, roots_from_pem};
use rag_bridge::store::write_atomic;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::problem::Problem;

const FILE: &str = "settings.json";
const CA_DIR: &str = "ca";
/// A PEM file of certificates is a few kilobytes.
const MAX_CA_BYTES: u64 = 256 * 1024;

/// A Hub the person chose to trust.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedHub {
    /// `https://host[:port]`, canonical.
    pub url: String,
    /// Our copy of the CA certificates, when the Hub's CA is not in the
    /// Windows store.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_file: Option<String>,
}

/// The server name a folder was registered under in Claude Code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub binding_id: String,
    pub dir: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub version: u32,
    #[serde(default)]
    pub hubs: Vec<TrustedHub>,
    /// Closing the window hides it in the tray instead of leaving the app.
    #[serde(default)]
    pub close_to_tray: bool,
    #[serde(default)]
    pub links: Vec<Link>,
}

/// The settings on disk; one writer at a time inside this process (the app
/// runs once per person).
pub struct SettingsStore {
    dir: PathBuf,
    lock: Mutex<()>,
}

impl SettingsStore {
    pub fn at(dir: PathBuf) -> Self {
        Self {
            dir,
            lock: Mutex::new(()),
        }
    }

    /// `RAG_DESKTOP_HOME`, else `%LOCALAPPDATA%\RAGStudio\desktop`.
    pub fn locate() -> Result<Self, Problem> {
        if let Some(dir) = std::env::var_os("RAG_DESKTOP_HOME").filter(|v| !v.is_empty()) {
            return Ok(Self::at(PathBuf::from(dir)));
        }
        let base = std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .ok_or_else(|| Problem::local("LOCALAPPDATA is not set; set RAG_DESKTOP_HOME"))?;
        Ok(Self::at(
            PathBuf::from(base).join("RAGStudio").join("desktop"),
        ))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn guard(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn read(&self) -> Result<Settings, Problem> {
        let path = self.dir.join(FILE);
        match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
                Problem::new(
                    "settings_damaged",
                    format!("{} is damaged: {error}", path.display()),
                )
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Settings {
                version: 1,
                ..Settings::default()
            }),
            Err(error) => Err(Problem::local(format!(
                "cannot read {}: {error}",
                path.display()
            ))),
        }
    }

    pub fn load(&self) -> Result<Settings, Problem> {
        let _guard = self.guard();
        self.read()
    }

    /// Reads, changes and writes the file. Damaged settings are reported,
    /// never replaced.
    pub fn change<T>(&self, change: impl FnOnce(&mut Settings) -> T) -> Result<T, Problem> {
        let _guard = self.guard();
        let mut settings = self.read()?;
        let out = change(&mut settings);
        self.create_dir(&self.dir)?;
        let json = serde_json::to_vec_pretty(&settings)
            .map_err(|error| Problem::local(error.to_string()))?;
        write_atomic(&self.dir.join(FILE), &json).map_err(Problem::local)?;
        Ok(out)
    }

    fn create_dir(&self, dir: &Path) -> Result<(), Problem> {
        fs::create_dir_all(dir)
            .map_err(|error| Problem::local(format!("cannot create {}: {error}", dir.display())))
    }

    /// Copies the certificates of a PEM file here, under a name made from
    /// their content, and returns the copy.
    pub fn keep_ca(&self, pem: &[u8]) -> Result<String, Problem> {
        let dir = self.dir.join(CA_DIR);
        self.create_dir(&dir)?;
        let digest = Sha256::digest(pem);
        let name: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
        let path = dir.join(format!("{name}.pem"));
        write_atomic(&path, pem).map_err(Problem::local)?;
        Ok(path.to_string_lossy().into_owned())
    }

    /// Removes our copy of a CA file; a path outside our folder is left
    /// alone.
    pub fn drop_ca(&self, path: &str) {
        let path = Path::new(path);
        if path.parent() == Some(self.dir.join(CA_DIR).as_path()) {
            let _ = fs::remove_file(path);
        }
    }
}

/// Reads a PEM file the person chose: certificates only, of a sane size.
/// Returns its bytes and the fingerprints to compare.
pub fn read_ca(path: &str) -> Result<(Vec<u8>, Vec<String>), Problem> {
    let bad = |message: String| Problem::new("bad_ca_file", message);
    let size = fs::metadata(path)
        .map_err(|error| bad(format!("cannot read the CA file: {error}")))?
        .len();
    if size > MAX_CA_BYTES {
        return Err(bad("the CA file is too large".into()));
    }
    let pem = fs::read(path).map_err(|error| bad(format!("cannot read the CA file: {error}")))?;
    if pem.windows(11).any(|w| w == b"PRIVATE KEY") {
        return Err(bad(
            "the file holds a private key; choose the CA certificate only".into(),
        ));
    }
    roots_from_pem(&pem).map_err(bad)?;
    let fingerprints = pem_fingerprints(&pem).map_err(bad)?;
    Ok((pem, fingerprints))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_start_empty_and_survive_a_restart() {
        let dir = tempfile::tempdir().expect("tmp");
        let store = SettingsStore::at(dir.path().join("desktop"));
        let first = store.load().expect("empty");
        assert!(first.hubs.is_empty() && !first.close_to_tray);
        assert!(
            !dir.path().join("desktop").exists(),
            "reading writes nothing"
        );
        store
            .change(|s| {
                s.close_to_tray = true;
                s.hubs.push(TrustedHub {
                    url: "https://hub.lab.internal".into(),
                    ca_file: None,
                });
            })
            .expect("save");
        let again = SettingsStore::at(dir.path().join("desktop"))
            .load()
            .expect("load");
        assert!(again.close_to_tray);
        assert_eq!(again.hubs[0].url, "https://hub.lab.internal");
    }

    #[test]
    fn damaged_settings_are_reported_and_never_replaced() {
        let dir = tempfile::tempdir().expect("tmp");
        let store = SettingsStore::at(dir.path().to_path_buf());
        fs::write(dir.path().join(FILE), b"{ not json").expect("write");
        assert_eq!(store.load().expect_err("damaged").code, "settings_damaged");
        assert_eq!(
            store
                .change(|s| s.close_to_tray = true)
                .expect_err("kept")
                .code,
            "settings_damaged"
        );
        assert_eq!(
            fs::read(dir.path().join(FILE)).expect("read"),
            b"{ not json"
        );
    }

    #[test]
    fn a_ca_file_must_hold_certificates_and_no_key() {
        let dir = tempfile::tempdir().expect("tmp");
        let write = |name: &str, text: &[u8]| {
            let path = dir.path().join(name);
            fs::write(&path, text).expect("write");
            path.to_string_lossy().into_owned()
        };
        for path in [
            write("empty.pem", b""),
            write("text.pem", b"hello"),
            write(
                "key.pem",
                b"-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n",
            ),
            write("big.pem", &vec![b'a'; MAX_CA_BYTES as usize + 1]),
            dir.path()
                .join("missing.pem")
                .to_string_lossy()
                .into_owned(),
        ] {
            assert_eq!(read_ca(&path).expect_err(&path).code, "bad_ca_file");
        }
        // Only our own copies are ever deleted.
        let store = SettingsStore::at(dir.path().join("desktop"));
        let copy = store.keep_ca(b"any").expect("copy");
        assert!(Path::new(&copy).is_file());
        let outside = write("outside.pem", b"x");
        store.drop_ca(&outside);
        assert!(Path::new(&outside).is_file());
        store.drop_ca(&copy);
        assert!(!Path::new(&copy).exists());
    }
}
