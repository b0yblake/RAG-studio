//! Local accounts. Only Hub operators manage accounts; operators gain no
//! project content by that role (PLAN 3.3: operation is separate from
//! business read access).

use rag_store::rusqlite::{self, Connection, OptionalExtension, Transaction, params};

use crate::audit::{self, Event, Outcome};
use crate::{AuthError, DbResult, NOW, Principal, new_id, password, sessions};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserView {
    pub id: String,
    pub login: String,
    pub display_name: String,
    pub status: String,
    pub hub_operator: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Active,
    Disabled,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Disabled => "disabled",
        }
    }
}

/// Logins are 3–64 characters of `a-z 0-9 . _ -`, starting with a letter or
/// digit, compared without case. Returns the lower-case form.
pub fn normalize_login(login: &str) -> Result<String, AuthError> {
    let login = login.trim().to_lowercase();
    let len = login.chars().count();
    let first_ok = login
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric());
    let all_ok = login
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'));
    if !(3..=64).contains(&len) || !first_ok || !all_ok {
        return Err(AuthError::Invalid("invalid_login"));
    }
    Ok(login)
}

pub fn normalize_display_name(name: &str) -> Result<String, AuthError> {
    let name = name.trim();
    let len = name.chars().count();
    if !(1..=100).contains(&len) || name.chars().any(char::is_control) {
        return Err(AuthError::Invalid("invalid_display_name"));
    }
    Ok(name.to_owned())
}

/// Checks the policy and hashes the password. CPU-heavy: call it outside
/// the store's write transaction.
pub fn prepare_password(login: &str, password: &str) -> Result<String, AuthError> {
    password::check_policy(login, password)?;
    password::hash(password)
}

/// Re-reads the actor from the database: the principal handed in may be a
/// few milliseconds old.
pub(crate) fn is_active_operator(conn: &Connection, user_id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM users WHERE id = ?1 AND status = 'active' AND hub_operator = 1)",
        [user_id],
        |row| row.get::<_, i64>(0),
    )
    .map(|found| found == 1)
}

pub fn count_active_operators(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT count(*) FROM users WHERE status = 'active' AND hub_operator = 1",
        [],
        |row| row.get(0),
    )
}

fn view(row: &rusqlite::Row<'_>) -> rusqlite::Result<UserView> {
    Ok(UserView {
        id: row.get(0)?,
        login: row.get(1)?,
        display_name: row.get(2)?,
        status: row.get(3)?,
        hub_operator: row.get::<_, i64>(4)? == 1,
    })
}

const USER_COLUMNS: &str = "id, login, display_name, status, hub_operator";

fn insert_user(
    tx: &Transaction<'_>,
    login: &str,
    display_name: &str,
    phc: &str,
    hub_operator: bool,
) -> DbResult<UserView> {
    let (login, display_name) = match (normalize_login(login), normalize_display_name(display_name))
    {
        (Ok(login), Ok(name)) => (login, name),
        (Err(error), _) | (_, Err(error)) => return Ok(Err(error)),
    };
    let (login, display_name) = (login.as_str(), display_name.as_str());
    let taken: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM users WHERE login = ?1)",
        [login],
        |row| row.get::<_, i64>(0).map(|v| v == 1),
    )?;
    if taken {
        return Ok(Err(AuthError::Conflict("login_taken")));
    }
    let id = new_id();
    tx.execute(
        &format!(
            "INSERT INTO users (id, login, display_name, status, hub_operator, password_hash, created_at, updated_at)
             VALUES (?1, ?2, ?3, 'active', ?4, ?5, {NOW}, {NOW})"
        ),
        params![id, login, display_name, i64::from(hub_operator), phc],
    )?;
    Ok(Ok(UserView {
        id,
        login: login.to_owned(),
        display_name: display_name.to_owned(),
        status: Status::Active.as_str().to_owned(),
        hub_operator,
    }))
}

/// First operator, created from the local console while the Hub is stopped
/// (the data root lock proves local, exclusive access). There is no default
/// account or password.
pub fn bootstrap_operator(
    tx: &Transaction<'_>,
    login: &str,
    display_name: &str,
    phc: &str,
) -> DbResult<UserView> {
    let created = insert_user(tx, login, display_name, phc, true)?;
    if let Ok(user) = &created {
        audit::record(
            tx,
            &Event {
                action: "operator.bootstrap",
                object_id: Some(&user.id),
                ..Event::default()
            },
            Outcome::Ok,
        )?;
    }
    Ok(created)
}

pub struct NewUser<'a> {
    pub login: &'a str,
    pub display_name: &'a str,
    /// From [`prepare_password`].
    pub password_phc: &'a str,
    pub hub_operator: bool,
}

pub fn create_user(
    tx: &Transaction<'_>,
    actor: &Principal,
    user: &NewUser<'_>,
    request_id: Option<&str>,
) -> DbResult<UserView> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "user.create",
        ..Event::default()
    };
    if !is_active_operator(tx, &actor.user_id)? {
        audit::record(
            tx,
            &Event {
                reason: Some("operator_required"),
                ..event
            },
            Outcome::Denied,
        )?;
        return Ok(Err(AuthError::Forbidden("operator_required")));
    }
    let created = insert_user(
        tx,
        user.login,
        user.display_name,
        user.password_phc,
        user.hub_operator,
    )?;
    match &created {
        Ok(view) => audit::record(
            tx,
            &Event {
                object_id: Some(&view.id),
                ..event
            },
            Outcome::Ok,
        )?,
        Err(AuthError::Conflict(code)) => audit::record(
            tx,
            &Event {
                reason: Some(code),
                ..event
            },
            Outcome::Denied,
        )?,
        Err(_) => {}
    }
    Ok(created)
}

pub fn list_users(
    conn: &Connection,
    actor: &Principal,
) -> rusqlite::Result<Result<Vec<UserView>, AuthError>> {
    if !is_active_operator(conn, &actor.user_id)? {
        return Ok(Err(AuthError::Forbidden("operator_required")));
    }
    let mut stmt = conn.prepare(&format!("SELECT {USER_COLUMNS} FROM users ORDER BY login"))?;
    let users = stmt
        .query_map([], view)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Ok(users))
}

/// Raises `policy_rev` of every project where the user is a member, directly
/// or through a group, so any later check sees a new policy revision.
pub(crate) fn bump_projects_of_user(tx: &Transaction<'_>, user_id: &str) -> rusqlite::Result<()> {
    tx.execute(
        &format!(
            "UPDATE projects SET policy_rev = policy_rev + 1, updated_at = {NOW}
             WHERE id IN (SELECT project_id FROM memberships
                          WHERE user_id = ?1
                             OR group_id IN (SELECT group_id FROM group_members WHERE user_id = ?1))"
        ),
        [user_id],
    )?;
    Ok(())
}

/// Disables or re-enables an account. Disabling revokes every session of the
/// account at once; the next request of that user fails.
pub fn set_status(
    tx: &Transaction<'_>,
    actor: &Principal,
    target_id: &str,
    status: Status,
    request_id: Option<&str>,
) -> DbResult<UserView> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "user.status",
        object_id: Some(target_id),
        ..Event::default()
    };
    if !is_active_operator(tx, &actor.user_id)? {
        audit::record(
            tx,
            &Event {
                reason: Some("operator_required"),
                ..event
            },
            Outcome::Denied,
        )?;
        return Ok(Err(AuthError::Forbidden("operator_required")));
    }
    if target_id == actor.user_id {
        audit::record(
            tx,
            &Event {
                reason: Some("self_change"),
                ..event
            },
            Outcome::Denied,
        )?;
        return Ok(Err(AuthError::Forbidden("self_change")));
    }
    let exists: Option<UserView> = tx
        .query_row(
            &format!("SELECT {USER_COLUMNS} FROM users WHERE id = ?1"),
            [target_id],
            view,
        )
        .optional()?;
    let Some(mut user) = exists else {
        return Ok(Err(AuthError::NotFound));
    };
    tx.execute(
        &format!("UPDATE users SET status = ?2, failed_logins = 0, locked_until = NULL, updated_at = {NOW} WHERE id = ?1"),
        params![target_id, status.as_str()],
    )?;
    if status == Status::Disabled {
        sessions::revoke_all_for_user(tx, target_id, None)?;
    }
    bump_projects_of_user(tx, target_id)?;
    audit::record(
        tx,
        &Event {
            reason: Some(status.as_str()),
            ..event
        },
        Outcome::Ok,
    )?;
    user.status = status.as_str().to_owned();
    Ok(Ok(user))
}

// ---------------------------------------------------------------------------
// Login: two phases so the Argon2 work runs outside the single writer.
// ---------------------------------------------------------------------------

/// Failed attempts before the account is locked for [`LOCK_MINUTES`].
pub const MAX_FAILED_LOGINS: i64 = 5;
pub const LOCK_MINUTES: i64 = 15;

/// What phase one read. `user_id` is `None` for an unknown login; the
/// caller still runs [`password::verify_dummy`] so timing does not differ.
#[derive(Debug, Clone)]
pub struct LoginCandidate {
    pub user_id: Option<String>,
    phc: Option<String>,
}

impl LoginCandidate {
    /// Runs the password check (real or dummy). CPU-heavy, no database.
    pub fn verify(&self, password: &str) -> bool {
        match &self.phc {
            Some(phc) => password::verify(password, phc),
            None => {
                password::verify_dummy(password);
                false
            }
        }
    }
}

/// Phase one: read-only lookup. Disabled accounts and accounts without a
/// password look like unknown ones.
pub fn login_lookup(conn: &Connection, login: &str) -> rusqlite::Result<LoginCandidate> {
    let Ok(login) = normalize_login(login) else {
        return Ok(LoginCandidate {
            user_id: None,
            phc: None,
        });
    };
    let found: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT id, password_hash FROM users WHERE login = ?1 AND status = 'active'",
            [&login],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(match found {
        Some((id, Some(phc))) => LoginCandidate {
            user_id: Some(id),
            phc: Some(phc),
        },
        _ => LoginCandidate {
            user_id: None,
            phc: None,
        },
    })
}

/// Phase two, inside the write transaction: re-checks status, lock and that
/// the hash did not change since phase one, records the outcome and opens a
/// session on success. Every failure is the same `InvalidCredentials`, so a
/// locked or disabled account cannot be told apart from a wrong password.
pub fn login_finish(
    tx: &Transaction<'_>,
    candidate: &LoginCandidate,
    password_ok: bool,
    request_id: Option<&str>,
) -> DbResult<(Principal, sessions::NewSession)> {
    let event = Event {
        request_id,
        action: "auth.login",
        ..Event::default()
    };
    let Some(user_id) = candidate.user_id.as_deref() else {
        audit::record(
            tx,
            &Event {
                reason: Some("invalid_credentials"),
                ..event
            },
            Outcome::Denied,
        )?;
        return Ok(Err(AuthError::InvalidCredentials));
    };
    let current: Option<(Principal, Option<String>, bool)> = tx
        .query_row(
            &format!(
                "SELECT id, login, display_name, hub_operator, password_hash,
                        coalesce(locked_until > {NOW}, 0)
                 FROM users WHERE id = ?1 AND status = 'active'"
            ),
            [user_id],
            |row| {
                Ok((
                    Principal {
                        user_id: row.get(0)?,
                        login: row.get(1)?,
                        display_name: row.get(2)?,
                        hub_operator: row.get::<_, i64>(3)? == 1,
                    },
                    row.get(4)?,
                    row.get::<_, i64>(5)? == 1,
                ))
            },
        )
        .optional()?;
    let event = Event {
        object_id: Some(user_id),
        ..event
    };
    let Some((principal, phc, locked)) = current else {
        audit::record(
            tx,
            &Event {
                reason: Some("invalid_credentials"),
                ..event
            },
            Outcome::Denied,
        )?;
        return Ok(Err(AuthError::InvalidCredentials));
    };
    if phc != candidate.phc {
        audit::record(
            tx,
            &Event {
                reason: Some("credentials_changed"),
                ..event
            },
            Outcome::Denied,
        )?;
        return Ok(Err(AuthError::InvalidCredentials));
    }
    if locked {
        audit::record(
            tx,
            &Event {
                reason: Some("account_locked"),
                ..event
            },
            Outcome::Denied,
        )?;
        return Ok(Err(AuthError::InvalidCredentials));
    }
    if !password_ok {
        tx.execute(
            "UPDATE users SET
               failed_logins = CASE WHEN failed_logins + 1 >= ?2 THEN 0 ELSE failed_logins + 1 END,
               locked_until = CASE WHEN failed_logins + 1 >= ?2
                                   THEN strftime('%Y-%m-%dT%H:%M:%fZ', 'now', ?3) ELSE locked_until END
             WHERE id = ?1",
            params![user_id, MAX_FAILED_LOGINS, format!("+{LOCK_MINUTES} minutes")],
        )?;
        audit::record(
            tx,
            &Event {
                reason: Some("invalid_credentials"),
                ..event
            },
            Outcome::Denied,
        )?;
        return Ok(Err(AuthError::InvalidCredentials));
    }
    tx.execute(
        "UPDATE users SET failed_logins = 0, locked_until = NULL WHERE id = ?1",
        [user_id],
    )?;
    let session = match sessions::create(tx, user_id)? {
        Ok(session) => session,
        Err(error) => return Ok(Err(error)),
    };
    audit::record(
        tx,
        &Event {
            actor: Some(&principal),
            object_id: Some(&session.id),
            ..event
        },
        Outcome::Ok,
    )?;
    Ok(Ok((principal, session)))
}

/// Current PHC string of the account, for phase one of a password change.
pub fn password_hash_of(conn: &Connection, user_id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT password_hash FROM users WHERE id = ?1 AND status = 'active'",
        [user_id],
        |row| row.get(0),
    )
    .optional()
    .map(Option::flatten)
}

/// Phase two of a password change. `seen_phc` is what phase one verified
/// the current password against; `current_ok` its result. Revokes every
/// other session of the account; the calling session stays.
pub fn change_password(
    tx: &Transaction<'_>,
    actor: &Principal,
    session_id: &str,
    seen_phc: &str,
    current_ok: bool,
    new_phc: &str,
    request_id: Option<&str>,
) -> DbResult<()> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "user.password",
        object_id: Some(&actor.user_id),
        ..Event::default()
    };
    let stored = password_hash_of(tx, &actor.user_id)?;
    if !current_ok || stored.as_deref() != Some(seen_phc) {
        audit::record(
            tx,
            &Event {
                reason: Some("invalid_credentials"),
                ..event
            },
            Outcome::Denied,
        )?;
        return Ok(Err(AuthError::InvalidCredentials));
    }
    tx.execute(
        &format!("UPDATE users SET password_hash = ?2, failed_logins = 0, locked_until = NULL, updated_at = {NOW} WHERE id = ?1"),
        params![actor.user_id, new_phc],
    )?;
    sessions::revoke_all_for_user(tx, &actor.user_id, Some(session_id))?;
    audit::record(tx, &event, Outcome::Ok)?;
    Ok(Ok(()))
}
