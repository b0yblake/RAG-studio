//! Scoped retrieval of the Hub (L03-T03, L03-T05; K02, K04).
//!
//! Every call first decides which published documents the caller may read
//! right now ([`scope`]): membership and restricted-document grants (the
//! L02 policy), the AI channel, the document's state and current head in
//! the project's active snapshot. Only then are candidates fetched and
//! ranked, so forbidden documents produce no hit, no excerpt and no
//! statistic: BM25 is computed over the caller's own scope, never over the
//! whole FTS table ([`rank`]).
//!
//! Quotes come from `source_text` only; headings are reported separately.
//! The raw query never becomes FTS syntax: it is reduced to folded words
//! and literal codes, each quoted as one token ([`query`]).
//!
//! [`evidence`] opens one window of a cited chunk (`get_chunk`) and reports
//! the index status, over the same scope; access is decided again just
//! before any answer leaves. [`wire`] is the JSON of all three, shared by
//! REST and, from L06, MCP.

pub mod cursor;
pub mod effect;
pub mod evidence;
pub mod excerpt;
pub mod query;
pub mod rank;
pub mod scope;
pub mod service;
pub mod vectors;
pub mod wire;

use rag_auth::AuthError;
use rag_store::rusqlite;

pub use cursor::CursorKey;
pub use evidence::Caller;
pub use scope::{Channel, Scope, VisibleDoc};
pub use vectors::VectorCache;

/// Default and largest number of hits (PLAN 4.3).
pub const DEFAULT_K: usize = 3;
pub const MAX_K: usize = 10;
/// Query length in characters (PLAN 4.3).
pub const MAX_QUERY_CHARS: usize = 512;
/// Excerpt length in Unicode characters (PLAN 4.3).
pub const MAX_EXCERPT_CHARS: usize = 520;

pub type SearchResult<T> = Result<Result<T, SearchError>, rusqlite::Error>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SearchError {
    /// Not signed in (401), not visible (404) or not allowed (403).
    #[error(transparent)]
    Auth(#[from] AuthError),
    /// Malformed request (400).
    #[error("invalid: {0}")]
    Invalid(&'static str),
    /// The snapshot named by the caller is no longer active: search again
    /// (409). Only reported after access was decided.
    #[error("stale snapshot")]
    StaleSnapshot { snapshot: Option<String> },
    /// The mode asked for cannot run now (503), e.g. `hybrid_unavailable`
    /// while no model is loaded or the snapshot is not fully embedded.
    #[error("unavailable: {0}")]
    Unavailable(&'static str),
}
