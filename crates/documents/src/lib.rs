//! Documents, drafts and revisions of the Hub (L03, PLAN 3.4 and 4.2).
//!
//! The store keeps the exact bytes a person saved (a SHA-256 addressed
//! blob); everything used for search is derived from them later and never
//! replaces them. A draft is private to its author (and project admins)
//! until it is published; nothing here puts draft text into the index.
//!
//! Functions take a connection or transaction from the Hub's store so the
//! Web, REST and later MCP paths share one decision path. Like `rag-auth`,
//! writes return `Result<Result<T, DocError>, rusqlite::Error>`: the outer
//! error rolls back, the inner one is a business outcome.

pub mod content;
pub mod history;
pub mod profiles;
pub mod publish;
pub mod restored;
pub mod rules;
pub mod service;
pub mod sync;
pub mod upload;
pub mod worker;

use rag_auth::AuthError;
use rag_store::rusqlite;
use sha2::{Digest, Sha256};

pub use content::{MAX_DOCUMENT_BYTES, MediaType};

/// SQL expression for "now" in the store's UTC text format.
pub(crate) const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')";

pub type DocResult<T> = Result<Result<T, DocError>, rusqlite::Error>;

/// Business outcome of a document operation. Codes are stable and safe to
/// return to the client; none of them carries document content.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DocError {
    /// Not signed in, not visible (404) or not allowed (403).
    #[error(transparent)]
    Auth(#[from] AuthError),
    /// Malformed input: path, characters, hash (400).
    #[error("invalid: {0}")]
    Invalid(&'static str),
    /// Content larger than [`MAX_DOCUMENT_BYTES`] (413).
    #[error("document too large")]
    TooLarge,
    /// Only Markdown and plain text are accepted (415).
    #[error("unsupported media type: {0}")]
    UnsupportedMediaType(&'static str),
    /// Content refused for safety: executable HTML, private key (422).
    #[error("unsafe content: {0}")]
    Unsafe(&'static str),
    /// A conditional write without `If-Match` (428).
    #[error("precondition required")]
    PreconditionRequired,
    /// `If-Match` does not name the current version (412).
    #[error("precondition failed")]
    PreconditionFailed { current_etag: String },
    /// The state does not allow the change (409).
    #[error("conflict: {0}")]
    Conflict(&'static str),
    /// The draft was started from an older head: someone else published
    /// first. Nothing is merged automatically; the client starts a new
    /// draft from `head_revision_id`, carries its changes over and
    /// publishes again (409 `base_changed`).
    #[error("base revision changed")]
    BaseChanged {
        head_revision_id: Option<String>,
        etag: String,
    },
}

/// Parsed `If-Match` request header (RFC 9110 13.1.1), strong comparison.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IfMatch {
    Missing,
    /// `*` names no version, so it does not protect against lost updates;
    /// it is treated like a missing header.
    Any,
    Tags(Vec<String>),
}

impl IfMatch {
    pub fn parse(header: Option<&str>) -> Self {
        let Some(value) = header.map(str::trim).filter(|value| !value.is_empty()) else {
            return Self::Missing;
        };
        if value == "*" {
            return Self::Any;
        }
        // Weak tags (W/"...") never match under strong comparison: drop them.
        let tags = value
            .split(',')
            .map(str::trim)
            .filter_map(|tag| tag.strip_prefix('"')?.strip_suffix('"'))
            .filter(|tag| !tag.is_empty() && !tag.contains('"'))
            .map(str::to_owned)
            .collect();
        Self::Tags(tags)
    }

    /// `Ok(())` when the header names `current`.
    pub fn check(&self, current: &str) -> Result<(), DocError> {
        match self {
            Self::Missing | Self::Any => Err(DocError::PreconditionRequired),
            Self::Tags(tags) if tags.iter().any(|tag| tag == current) => Ok(()),
            Self::Tags(_) => Err(DocError::PreconditionFailed {
                current_etag: current.to_owned(),
            }),
        }
    }
}

pub(crate) fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// A fresh opaque entity tag (128 random bits, hex). Strong: it changes on
/// every change of the representation it names.
pub(crate) fn new_etag() -> Result<String, rusqlite::Error> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).map_err(|error| {
        rusqlite::Error::ToSqlConversionFailure(format!("no randomness: {error}").into())
    })?;
    Ok(hex(&bytes))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn if_match_uses_strong_comparison_and_needs_a_named_version() {
        assert_eq!(IfMatch::parse(None), IfMatch::Missing);
        assert_eq!(IfMatch::parse(Some("  ")), IfMatch::Missing);
        assert_eq!(IfMatch::parse(Some("*")), IfMatch::Any);
        assert_eq!(
            IfMatch::parse(Some("\"a\", W/\"b\", \"c\"")),
            IfMatch::Tags(vec!["a".into(), "c".into()])
        );
        assert_eq!(IfMatch::Any.check("a"), Err(DocError::PreconditionRequired));
        assert_eq!(IfMatch::parse(Some("\"a\"")).check("a"), Ok(()));
        assert_eq!(
            IfMatch::parse(Some("W/\"a\"")).check("a"),
            Err(DocError::PreconditionFailed {
                current_etag: "a".into()
            })
        );
    }

    #[test]
    fn sha256_is_lowercase_hex() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
