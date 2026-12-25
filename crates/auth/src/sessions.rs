//! Web sessions. The cookie carries a random 256-bit token; the database
//! keeps only its SHA-256. A session ends at an absolute deadline, after an
//! idle period, at logout, or when the account is disabled. Validation
//! reads the database on every request, so a revocation applies to the
//! next one.

use rag_store::rusqlite::{self, Connection, OptionalExtension, Transaction, params};

use crate::{AuthError, NOW, Principal, new_id, token};

/// Absolute lifetime of a session.
pub const ABSOLUTE_HOURS: i64 = 12;
/// A session unused for this long is no longer accepted.
pub const IDLE_MINUTES: i64 = 30;
/// `last_seen_at` is refreshed at most this often to spare the writer.
pub const TOUCH_SECONDS: i64 = 60;

/// A freshly issued session. `token` and `csrf` go to the client once.
#[derive(Debug)]
pub struct NewSession {
    pub id: String,
    pub token: token::Secret,
    pub csrf: token::Secret,
    pub expires_at: String,
}

#[derive(Debug, Clone)]
pub struct ActiveSession {
    pub session_id: String,
    pub principal: Principal,
    csrf_verifier: Vec<u8>,
    /// `last_seen_at` is older than [`TOUCH_SECONDS`].
    pub needs_touch: bool,
}

impl ActiveSession {
    /// The CSRF token sent in the request header belongs to this session.
    pub fn csrf_matches(&self, presented: &str) -> bool {
        token::matches(presented, &self.csrf_verifier)
    }
}

pub fn create(
    tx: &Transaction<'_>,
    user_id: &str,
) -> rusqlite::Result<Result<NewSession, AuthError>> {
    let (token, csrf) = match (token::new_secret(), token::new_secret()) {
        (Ok(token), Ok(csrf)) => (token, csrf),
        (Err(error), _) | (_, Err(error)) => return Ok(Err(error)),
    };
    let id = new_id();
    let expires_at: String = tx.query_row(
        &format!(
            "INSERT INTO sessions (id, user_id, token_hash, csrf_hash, created_at, last_seen_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, {NOW}, {NOW}, strftime('%Y-%m-%dT%H:%M:%fZ', 'now', ?5))
             RETURNING expires_at"
        ),
        params![id, user_id, token.verifier.as_slice(), csrf.verifier.as_slice(), format!("+{ABSOLUTE_HOURS} hours")],
        |row| row.get(0),
    )?;
    Ok(Ok(NewSession {
        id,
        token,
        csrf,
        expires_at,
    }))
}

/// The session behind a presented cookie value, if it is still valid and
/// its account is active. Malformed values never reach the database.
pub fn validate(conn: &Connection, presented: &str) -> rusqlite::Result<Option<ActiveSession>> {
    if !token::well_formed(presented) {
        return Ok(None);
    }
    let verifier = token::verifier(presented);
    conn.query_row(
        &format!(
            "SELECT s.id, s.csrf_hash, u.id, u.login, u.display_name, u.hub_operator,
                    s.last_seen_at < strftime('%Y-%m-%dT%H:%M:%fZ', 'now', ?2)
             FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ?1
               AND s.revoked_at IS NULL
               AND s.expires_at > {NOW}
               AND s.last_seen_at > strftime('%Y-%m-%dT%H:%M:%fZ', 'now', ?3)
               AND s.csrf_hash IS NOT NULL
               AND u.status = 'active'"
        ),
        params![
            verifier.as_slice(),
            format!("-{TOUCH_SECONDS} seconds"),
            format!("-{IDLE_MINUTES} minutes")
        ],
        |row| {
            Ok(ActiveSession {
                session_id: row.get(0)?,
                csrf_verifier: row.get(1)?,
                principal: Principal {
                    user_id: row.get(2)?,
                    login: row.get(3)?,
                    display_name: row.get(4)?,
                    hub_operator: row.get::<_, i64>(5)? == 1,
                },
                needs_touch: row.get::<_, i64>(6)? == 1,
            })
        },
    )
    .optional()
}

/// Whether a session validated earlier in this request is still open: asked
/// again before an answer that took long to make leaves the Hub. The
/// account and the project are decided again by the search itself.
pub fn still_open(conn: &Connection, session_id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        &format!(
            "SELECT EXISTS (SELECT 1 FROM sessions
                 WHERE id = ?1 AND revoked_at IS NULL AND expires_at > {NOW})"
        ),
        [session_id],
        |row| row.get(0),
    )
}

/// Records activity for the idle timeout.
pub fn touch(tx: &Transaction<'_>, session_id: &str) -> rusqlite::Result<()> {
    tx.execute(
        &format!("UPDATE sessions SET last_seen_at = {NOW} WHERE id = ?1 AND revoked_at IS NULL"),
        [session_id],
    )?;
    Ok(())
}

/// Ends one session (logout). Returns whether it was still open.
pub fn revoke(tx: &Transaction<'_>, session_id: &str) -> rusqlite::Result<bool> {
    let changed = tx.execute(
        &format!("UPDATE sessions SET revoked_at = {NOW} WHERE id = ?1 AND revoked_at IS NULL"),
        [session_id],
    )?;
    Ok(changed == 1)
}

/// Ends every open session of an account, except `keep` if given.
pub fn revoke_all_for_user(
    tx: &Transaction<'_>,
    user_id: &str,
    keep: Option<&str>,
) -> rusqlite::Result<usize> {
    tx.execute(
        &format!(
            "UPDATE sessions SET revoked_at = {NOW}
             WHERE user_id = ?1 AND revoked_at IS NULL AND (?2 IS NULL OR id <> ?2)"
        ),
        params![user_id, keep],
    )
}
