//! Backups of the Hub's library and restoring one (L14, ADR 0016).
//!
//! * [`create`] copies the library while the Hub works, checks the copy and
//!   every stored text in it, and seals it into one encrypted file.
//! * [`access`] writes the current rights and withdrawals to a small file of
//!   the same kind, often, so that a restore knows what was taken away after
//!   the backup.
//! * [`restore`] brings a backup to an empty data root. No session, device or
//!   token survives. Rights come back only as far as the newest known state
//!   confirms them; what nobody can confirm waits for a person.
//!
//! The Hub's machine holds a [`key::BackupKey`], which can make backups but
//! not read them. The [`key::RestoreKey`] that reads them stays elsewhere.

pub mod access;
pub mod container;
pub mod create;
pub mod key;
pub mod restore;

use rag_store::StoreError;

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error("{what}: {source}")]
    Io {
        what: String,
        source: std::io::Error,
    },
    #[error("store: {0}")]
    Store(#[from] StoreError),
    /// A key file cannot be used here; the text says why.
    #[error("key: {0}")]
    Key(&'static str),
    /// The file is not a whole backup made with this key.
    #[error("not a valid backup for this key: {0}")]
    Container(&'static str),
    /// The library itself has a fault: nothing was written.
    #[error("the library is damaged: {0}")]
    Damaged(String),
    /// The command cannot run as asked; nothing was changed.
    #[error("{0}")]
    Refused(String),
    #[error("encryption failed")]
    Crypto,
}

impl BackupError {
    pub(crate) fn io(what: impl Into<String>) -> impl FnOnce(std::io::Error) -> Self {
        let what = what.into();
        move |source| Self::Io { what, source }
    }

    /// The disk ran out of space.
    pub fn is_full(&self) -> bool {
        match self {
            Self::Io { source, .. } => source.kind() == std::io::ErrorKind::StorageFull,
            Self::Store(error) => error.is_full(),
            _ => false,
        }
    }
}

pub type Result<T> = std::result::Result<T, BackupError>;

/// SQL for "now" in the store's UTC text format.
pub(crate) const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')";

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
        .collect()
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    hex(aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, bytes).as_ref())
}
