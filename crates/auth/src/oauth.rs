//! People and AI clients that sign in through the organisation's identity
//! provider (L09, ADR 0003). The Hub is a resource server: it checks the
//! provider's access tokens (`rag-mcp-http`) and decides here what a valid
//! one may read.
//!
//! A valid token is not enough. Three things must hold in the Hub at each
//! request: an operator linked the person at the provider to an active
//! account; that person allowed this client to read this project from the
//! Connections screen; and the permission was not revoked or run out. What
//! can be read is then the same as for a paired device of that person on
//! that channel, decided by the same code.

use rag_store::rusqlite::{self, Connection, OptionalExtension, Transaction, params};

use crate::accounts::is_active_operator;
use crate::audit::{self, Event, Outcome};
use crate::devices::{
    self, BINDING_TTL_DAYS, BindingView, DeviceSession, after, load_binding_view, needs_touch,
    owner_principal, project_cloud_channels, revoke_tokens_and_binding,
};
use crate::policy::{self, Action, Decision};
use crate::projects::decision_error;
use crate::{AuthError, DbResult, Principal, new_id};

/// Longest subject or client id accepted.
const MAX_ID_CHARS: usize = 255;

/// An AI client the operator registered in the Hub's configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    /// Its `client_id` at the identity provider.
    pub id: String,
    /// The cloud channel everything it reads goes to.
    pub channel: &'static str,
    pub label: &'static str,
}

/// Who a checked access token speaks for.
#[derive(Debug, Clone, Copy)]
pub struct Bearer<'a> {
    pub issuer: &'a str,
    pub subject: &'a str,
    pub client: &'a Client,
}

// --------------------------------------------------------- identities ----

fn require_operator(
    conn: &Connection,
    actor: &Principal,
    event: &Event<'_>,
) -> rusqlite::Result<Result<(), AuthError>> {
    if is_active_operator(conn, &actor.user_id)? {
        return Ok(Ok(()));
    }
    audit::record(
        conn,
        &Event {
            reason: Some("operator_required"),
            ..*event
        },
        Outcome::Denied,
    )?;
    Ok(Err(AuthError::Forbidden("operator_required")))
}

/// Ends every OAuth permission of a person; paired devices stay.
fn revoke_clients(
    tx: &Transaction<'_>,
    user_id: &str,
    reason: &str,
    now: &str,
) -> rusqlite::Result<()> {
    let ids: Vec<String> = {
        let mut stmt = tx.prepare_cached(
            "SELECT id FROM bindings
             WHERE user_id = ?1 AND oauth_client IS NOT NULL AND status = 'active'",
        )?;
        let rows = stmt.query_map([user_id], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for id in ids {
        revoke_tokens_and_binding(tx, &id, reason, now)?;
    }
    Ok(())
}

/// Links (or, with `None`, unlinks) the account `user_id` to a person at
/// the identity provider (Hub operators). Changing or removing the link
/// ends what that person had allowed: it was allowed for someone else's
/// sign-in.
pub fn set_identity(
    tx: &Transaction<'_>,
    actor: &Principal,
    user_id: &str,
    issuer: &str,
    subject: Option<&str>,
    now: &str,
    request_id: Option<&str>,
) -> DbResult<()> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "identity.link",
        object_id: Some(user_id),
        ..Event::default()
    };
    if let Err(error) = require_operator(tx, actor, &event)? {
        return Ok(Err(error));
    }
    let subject = subject.map(str::trim);
    if subject.is_some_and(|s| {
        s.is_empty() || s.chars().count() > MAX_ID_CHARS || s.chars().any(char::is_control)
    }) {
        return Ok(Err(AuthError::Invalid("invalid_subject")));
    }
    let exists: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM users WHERE id = ?1)",
        [user_id],
        |row| row.get(0),
    )?;
    if !exists {
        return Ok(Err(AuthError::NotFound));
    }
    let current = subject_of(tx, issuer, user_id)?;
    if current.as_deref() == subject {
        return Ok(Ok(()));
    }
    if let Some(subject) = subject
        && user_of(tx, issuer, subject)?.is_some()
    {
        return Ok(Err(AuthError::Conflict("subject_taken")));
    }
    tx.execute(
        "DELETE FROM oauth_identities WHERE issuer = ?1 AND user_id = ?2",
        params![issuer, user_id],
    )?;
    revoke_clients(tx, user_id, "identity_changed", now)?;
    if let Some(subject) = subject {
        tx.execute(
            "INSERT INTO oauth_identities (issuer, subject, user_id, linked_by, linked_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![issuer, subject, user_id, actor.user_id, now],
        )?;
    }
    audit::record(
        tx,
        &Event {
            reason: Some(if subject.is_some() {
                "linked"
            } else {
                "unlinked"
            }),
            ..event
        },
        Outcome::Ok,
    )?;
    Ok(Ok(()))
}

fn subject_of(conn: &Connection, issuer: &str, user_id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT subject FROM oauth_identities WHERE issuer = ?1 AND user_id = ?2",
        params![issuer, user_id],
        |row| row.get(0),
    )
    .optional()
}

fn user_of(conn: &Connection, issuer: &str, subject: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT user_id FROM oauth_identities WHERE issuer = ?1 AND subject = ?2",
        params![issuer, subject],
        |row| row.get(0),
    )
    .optional()
}

/// The subject an account is linked to (Hub operators).
pub fn get_identity(
    conn: &Connection,
    actor: &Principal,
    user_id: &str,
    issuer: &str,
) -> DbResult<Option<String>> {
    if !is_active_operator(conn, &actor.user_id)? {
        return Ok(Err(AuthError::Forbidden("operator_required")));
    }
    Ok(Ok(subject_of(conn, issuer, user_id)?))
}

// -------------------------------------------------------- permissions ----

/// What the Connections screen needs to offer an AI client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    /// The person's account is linked to a sign-in at the provider.
    pub identity_linked: bool,
    /// Cloud channels open for the project.
    pub open_channels: Vec<String>,
    /// What the person gave each of the clients asked about, in that order:
    /// the permission that is not revoked, also when its time is over.
    pub permissions: Vec<Option<BindingView>>,
}

pub fn offer(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    issuer: &str,
    clients: &[Client],
    now: &str,
) -> DbResult<Offer> {
    match policy::authorize(conn, actor, project_id, Action::ViewProject)? {
        Decision::Allow { .. } => {}
        decision => return Ok(Err(decision_error(decision))),
    }
    let permission = |client| match active_binding(conn, &actor.user_id, project_id, client)? {
        Some((id, _)) => load_binding_view(conn, &id, actor, now),
        None => Ok(None),
    };
    Ok(Ok(Offer {
        identity_linked: subject_of(conn, issuer, &actor.user_id)?.is_some(),
        open_channels: project_cloud_channels(conn, project_id)?.unwrap_or_default(),
        permissions: clients
            .iter()
            .map(permission)
            .collect::<rusqlite::Result<_>>()?,
    }))
}

/// The person allows `client` to read one project as them. Asking again
/// while it is allowed starts the period again; it is the same binding, so
/// what is connected keeps working.
pub fn allow(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    client: &Client,
    issuer: &str,
    now: &str,
    request_id: Option<&str>,
) -> DbResult<BindingView> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "client.allow",
        project_id: Some(project_id),
        ..Event::default()
    };
    let deny = |reason: &'static str| {
        audit::record(
            tx,
            &Event {
                reason: Some(reason),
                ..event
            },
            Outcome::Denied,
        )
    };
    match policy::authorize(tx, actor, project_id, Action::ViewProject)? {
        Decision::Allow { .. } => {}
        decision => {
            deny("not_visible")?;
            return Ok(Err(decision_error(decision)));
        }
    }
    let open = project_cloud_channels(tx, project_id)?.unwrap_or_default();
    if !open.iter().any(|c| c == client.channel) {
        deny("channel_not_enabled")?;
        return Ok(Err(AuthError::Forbidden("channel_not_enabled")));
    }
    if subject_of(tx, issuer, &actor.user_id)?.is_none() {
        deny("identity_not_linked")?;
        return Ok(Err(AuthError::Conflict("identity_not_linked")));
    }
    let expires_at = after(tx, now, BINDING_TTL_DAYS * 86_400)?;
    let id = match active_binding(tx, &actor.user_id, project_id, client)? {
        Some((id, _)) => {
            tx.execute(
                "UPDATE bindings SET expires_at = ?2 WHERE id = ?1",
                params![id, expires_at],
            )?;
            id
        }
        None => {
            // A permission given while the client was on another channel.
            revoke_client(tx, &actor.user_id, project_id, client, now)?;
            let id = new_id();
            tx.execute(
                "INSERT INTO bindings (id, user_id, project_id, device_label, channel, status,
                                       created_at, expires_at, oauth_client)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'active', ?6, ?7, ?8)",
                params![
                    id,
                    actor.user_id,
                    project_id,
                    client.label,
                    client.channel,
                    now,
                    expires_at,
                    client.id
                ],
            )?;
            id
        }
    };
    audit::record(
        tx,
        &Event {
            object_id: Some(&id),
            ..event
        },
        Outcome::Ok,
    )?;
    match load_binding_view(tx, &id, actor, now)? {
        Some(view) => Ok(Ok(view)),
        None => Ok(Err(AuthError::NotFound)),
    }
}

fn revoke_client(
    tx: &Transaction<'_>,
    user_id: &str,
    project_id: &str,
    client: &Client,
    now: &str,
) -> rusqlite::Result<()> {
    let old: Option<String> = tx
        .query_row(
            "SELECT id FROM bindings
             WHERE user_id = ?1 AND project_id = ?2 AND oauth_client = ?3 AND status = 'active'",
            params![user_id, project_id, client.id],
            |row| row.get(0),
        )
        .optional()?;
    match old {
        Some(id) => revoke_tokens_and_binding(tx, &id, "channel_changed", now),
        None => Ok(()),
    }
}

/// The permission a person gave a client for a project and when it ends,
/// unless revoked. The channel must still be the client's: a client moved
/// to another channel has to be allowed again.
fn active_binding(
    conn: &Connection,
    user_id: &str,
    project_id: &str,
    client: &Client,
) -> rusqlite::Result<Option<(String, String)>> {
    conn.query_row(
        "SELECT id, expires_at FROM bindings
         WHERE user_id = ?1 AND project_id = ?2 AND oauth_client = ?3 AND channel = ?4
               AND status = 'active'",
        params![user_id, project_id, client.id, client.channel],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()
}

/// What a checked token may read on `project_id`. `Ok(Err(code))` names
/// what is missing: `identity_not_linked`, `account_inactive` or
/// `client_not_allowed` (also for a project that does not exist, so the
/// answer says nothing about it).
pub fn authenticate(
    conn: &Connection,
    bearer: &Bearer<'_>,
    project_id: &str,
    now: &str,
) -> rusqlite::Result<Result<DeviceSession, &'static str>> {
    let Some(user_id) = user_of(conn, bearer.issuer, bearer.subject)? else {
        return Ok(Err("identity_not_linked"));
    };
    let Some(principal) = owner_principal(conn, &user_id)? else {
        return Ok(Err("account_inactive"));
    };
    let binding = active_binding(conn, &user_id, project_id, bearer.client)?;
    let Some((binding_id, _)) = binding.filter(|(_, ends)| ends.as_str() > now) else {
        return Ok(Err("client_not_allowed"));
    };
    let needs_touch = needs_touch(conn, &binding_id, now)?;
    Ok(Ok(DeviceSession {
        purpose: devices::Purpose::Read,
        binding_id,
        project_id: project_id.to_owned(),
        channel: bearer.client.channel.to_owned(),
        principal,
        needs_touch,
    }))
}

/// The channels an OAuth client may be registered for.
pub fn cloud_channel(name: &str) -> Option<&'static str> {
    devices::CLOUD_CHANNELS
        .iter()
        .find(|c| **c == name)
        .copied()
}
