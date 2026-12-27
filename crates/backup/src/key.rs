//! The two key files. Both are plain text the operator can move by hand.
//!
//! * The backup key lies on the Hub's machine: a public key to seal with and
//!   a secret that marks a backup as made here. It cannot open a backup.
//! * The restore key adds the private key. Whoever has it can read every
//!   backup, so it is kept away from the Hub and from the backups.

use std::io::Write;
use std::path::Path;

use rustls::crypto::aws_lc_rs::hpke::DH_KEM_X25519_HKDF_SHA256_AES_256;
use rustls::crypto::hpke::{Hpke, HpkePrivateKey, HpkePublicKey};

use crate::{BackupError, Result, hex, sha256, unhex};

const BACKUP_HEADER: &str = "rag-studio-backup-key-1";
const RESTORE_HEADER: &str = "rag-studio-restore-key-1";
const KEY_BYTES: usize = 32;

pub(crate) fn suite() -> &'static dyn Hpke {
    DH_KEM_X25519_HKDF_SHA256_AES_256
}

/// Makes backups. Cannot read them.
#[derive(Clone)]
pub struct BackupKey {
    pub(crate) public: Vec<u8>,
    pub(crate) mark: Vec<u8>,
}

/// Reads backups.
pub struct RestoreKey {
    pub(crate) private: HpkePrivateKey,
    pub(crate) backup: BackupKey,
}

impl std::fmt::Debug for BackupKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "BackupKey({})", self.id())
    }
}

impl std::fmt::Debug for RestoreKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RestoreKey({})", self.backup.id())
    }
}

/// A new pair.
pub fn generate() -> Result<RestoreKey> {
    let (public, private) = suite()
        .generate_key_pair()
        .map_err(|_| BackupError::Crypto)?;
    let mut mark = vec![0; KEY_BYTES];
    aws_lc_rs::rand::fill(&mut mark).map_err(|_| BackupError::Crypto)?;
    Ok(RestoreKey {
        private,
        backup: BackupKey {
            public: public.0,
            mark,
        },
    })
}

fn write_new(path: &Path, text: &str) -> Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(BackupError::io(format!("cannot create {}", path.display())))?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(BackupError::io(format!("cannot write {}", path.display())))
}

/// The value of each `name value` line after the header.
fn read(path: &Path) -> Result<(String, Vec<(String, String)>)> {
    let text = std::fs::read_to_string(path)
        .map_err(BackupError::io(format!("cannot read {}", path.display())))?;
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let header = lines.next().unwrap_or_default().to_owned();
    let values = lines
        .filter_map(|line| line.split_once(' '))
        .map(|(name, value)| (name.to_owned(), value.trim().to_owned()))
        .collect();
    Ok((header, values))
}

fn value(values: &[(String, String)], name: &str) -> Result<Vec<u8>> {
    values
        .iter()
        .find(|(key, _)| key == name)
        .and_then(|(_, value)| unhex(value))
        .filter(|bytes| bytes.len() == KEY_BYTES)
        .ok_or(BackupError::Key("the key file is incomplete"))
}

impl BackupKey {
    /// Names the pair in backups and reports. Not a secret.
    pub fn id(&self) -> String {
        sha256(&self.public)[..16].to_owned()
    }

    pub(crate) fn public(&self) -> HpkePublicKey {
        HpkePublicKey(self.public.clone())
    }

    /// Reads a backup key. A restore key is refused: it has no business on
    /// the machine that makes the backups.
    pub fn load(path: &Path) -> Result<Self> {
        let (header, values) = read(path)?;
        if header == RESTORE_HEADER {
            return Err(BackupError::Key(
                "this is the restore key; backups are made with the backup key, and the restore key must not lie on this machine",
            ));
        }
        if header != BACKUP_HEADER {
            return Err(BackupError::Key("not a backup key file"));
        }
        Ok(Self {
            public: value(&values, "public")?,
            mark: value(&values, "mark")?,
        })
    }

    /// Writes a new file; an existing one is never replaced.
    pub fn save(&self, path: &Path) -> Result<()> {
        write_new(
            path,
            &format!(
                "{BACKUP_HEADER}\npublic {}\nmark {}\n",
                hex(&self.public),
                hex(&self.mark)
            ),
        )
    }
}

impl RestoreKey {
    pub fn backup_key(&self) -> &BackupKey {
        &self.backup
    }

    pub fn load(path: &Path) -> Result<Self> {
        let (header, values) = read(path)?;
        if header == BACKUP_HEADER {
            return Err(BackupError::Key(
                "this is the backup key; reading a backup needs the restore key",
            ));
        }
        if header != RESTORE_HEADER {
            return Err(BackupError::Key("not a restore key file"));
        }
        let key = Self {
            private: value(&values, "private")?.into(),
            backup: BackupKey {
                public: value(&values, "public")?,
                mark: value(&values, "mark")?,
            },
        };
        // The two halves belong together.
        let (enc, sealed) = suite()
            .seal(b"check", b"", b"check", &key.backup.public())
            .map_err(|_| BackupError::Key("the key file is damaged"))?;
        match suite().open(&enc, b"check", b"", &sealed, &key.private) {
            Ok(plain) if plain == b"check" => Ok(key),
            _ => Err(BackupError::Key("the key file is damaged")),
        }
    }

    /// Writes a new file; an existing one is never replaced.
    pub fn save(&self, path: &Path) -> Result<()> {
        write_new(
            path,
            &format!(
                "{RESTORE_HEADER}\nprivate {}\npublic {}\nmark {}\n",
                hex(self.private.secret_bytes()),
                hex(&self.backup.public),
                hex(&self.backup.mark)
            ),
        )
    }
}
