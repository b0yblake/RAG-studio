//! Credentials after a restore (L14): none of them survives, and a password
//! can be set at the console.

use rag_store::rusqlite::{self, OptionalExtension, Transaction, params};

use crate::audit::{self, Event, Outcome};
use crate::{AuthError, DbResult, NOW, accounts, sessions};

/// Why a device stopped working, in its binding.
pub const REASON: &str = "library_restored";

/// What [`end_credentials`] ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Ended {
    pub sessions: usize,
    pub bindings: usize,
    pub tokens: usize,
    pub pairings: usize,
}

/// Ends every session, device binding, token and open pairing. People sign
/// in again and pair their devices again.
pub fn end_credentials(tx: &Transaction<'_>) -> rusqlite::Result<Ended> {
    Ok(Ended {
        sessions: tx.execute(
            &format!("UPDATE sessions SET revoked_at = {NOW} WHERE revoked_at IS NULL"),
            [],
        )?,
        bindings: tx.execute(
            &format!(
                "UPDATE bindings SET status = 'revoked', revoked_at = {NOW}, revoke_reason = ?1
                 WHERE status <> 'revoked'"
            ),
            [REASON],
        )?,
        tokens: tx.execute(
            &format!("UPDATE tokens SET revoked_at = {NOW} WHERE revoked_at IS NULL"),
            [],
        )?,
        pairings: tx.execute(
            &format!(
                "UPDATE pairings SET state = 'cancelled', closed_at = {NOW}
                 WHERE state IN ('issued', 'claimed', 'confirmed')"
            ),
            [],
        )?,
    })
}

/// Sets the password of an existing account from the local console, while
/// the Hub is stopped, and ends its sessions. Whether the account is active
/// does not change.
pub fn set_password(tx: &Transaction<'_>, login: &str, phc: &str) -> DbResult<()> {
    let login = match accounts::normalize_login(login) {
        Ok(login) => login,
        Err(error) => return Ok(Err(error)),
    };
    let user: Option<String> = tx
        .query_row("SELECT id FROM users WHERE login = ?1", [&login], |row| {
            row.get(0)
        })
        .optional()?;
    let Some(user) = user else {
        return Ok(Err(AuthError::Invalid("unknown_user")));
    };
    tx.execute(
        &format!(
            "UPDATE users SET password_hash = ?2, failed_logins = 0, locked_until = NULL,
                              updated_at = {NOW}
             WHERE id = ?1"
        ),
        params![user, phc],
    )?;
    // An account that waits for its rights keeps the new password, not the
    // one it had in the backup.
    tx.execute(
        "UPDATE held_accounts SET password_hash = NULL, password_known = 1 WHERE user_id = ?1",
        [&user],
    )?;
    sessions::revoke_all_for_user(tx, &user, None)?;
    audit::record(
        tx,
        &Event {
            action: "user.password",
            object_id: Some(&user),
            reason: Some("console"),
            ..Event::default()
        },
        Outcome::Ok,
    )?;
    Ok(Ok(()))
}
