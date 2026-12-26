//! Sending chosen files of a folder to the Hub as drafts (L11, ADR 0013).
//!
//! One way only, from the folder to the Hub, and only as far as a draft: a
//! person reviews and publishes on the Web. Nothing is sent, not even a
//! file name, before a person confirmed the list a preview showed; a file
//! that appears later waits for the same confirmation. The folder is never
//! written to.
//!
//! The Hub's published version, the person's draft there and the file here
//! are three things that may differ. Whatever this crate cannot send
//! without overwriting someone's work it reports and leaves alone.

pub mod book;
pub mod disk;
pub mod engine;
pub mod git;
pub mod graph;
pub mod hub;
pub mod pass;
pub mod place;
pub mod plan;
pub mod rules;
pub mod scan;
mod watch;

pub use engine::{Preview, Syncer, Timing};
pub use place::Place;
pub use rules::{Reason, SourceKind};

/// Why something was not done; `code` is stable, `message` is for the log
/// of a person who looks closer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncError {
    pub code: &'static str,
    pub message: String,
}

impl SyncError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for SyncError {}
