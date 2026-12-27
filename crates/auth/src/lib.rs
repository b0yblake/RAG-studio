//! Accounts, sessions and the permission service of the Hub (L02, ADR 0002).
//!
//! Every function works on a SQLite connection or transaction handed in by
//! the Hub's store, so Web, REST and later MCP share one decision path.
//! Writes return `Result<Result<T, AuthError>, rusqlite::Error>`: an outer
//! error rolls the transaction back; an inner `AuthError` is a business
//! outcome (denied, invalid, conflict) whose audit row is still committed.
//! Each mutating function checks everything before it writes.

pub mod accounts;
pub mod audit;
pub mod devices;
pub mod oauth;
pub mod password;
pub mod policy;
pub mod projects;
pub mod restored;
pub mod sessions;
pub mod token;

use rag_store::rusqlite;

pub use policy::{Action, Decision, Role};

/// SQL expression for "now" in the store's UTC text format.
pub(crate) const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')";

pub type DbResult<T> = Result<Result<T, AuthError>, rusqlite::Error>;

/// Business outcome of an account, session or permission operation. Codes
/// are stable and safe to return to the client.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    #[error("not authenticated")]
    Unauthenticated,
    /// The resource does not exist or the caller may not know it exists.
    #[error("not found")]
    NotFound,
    /// The caller can see the resource but may not perform the action.
    #[error("forbidden: {0}")]
    Forbidden(&'static str),
    #[error("invalid input: {0}")]
    Invalid(&'static str),
    #[error("conflict: {0}")]
    Conflict(&'static str),
    #[error("invalid credentials")]
    InvalidCredentials,
    #[error("too many attempts")]
    RateLimited { retry_after_secs: u64 },
    /// A device credential was refused (HTTP 401). The code tells the
    /// device what to do: `token_expired` (refresh), anything else (pair
    /// again).
    #[error("device credential rejected: {0}")]
    CredentialRejected(&'static str),
    #[error("internal: {0}")]
    Internal(String),
}

/// The authenticated person behind a request. Built only from an active
/// session of an active account; never from a client-supplied header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    pub user_id: String,
    pub login: String,
    pub display_name: String,
    /// Hub operation (users, projects, configuration). Grants no project
    /// content: operators read only projects they are members of.
    pub hub_operator: bool,
}

pub(crate) fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
