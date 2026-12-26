//! Append-only audit of security events, including denied ones. Metadata
//! only: never a password, cookie, token, query text or document content.

use rag_store::rusqlite::{self, Connection, params};

use crate::{NOW, Principal};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    Denied,
    Error,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Denied => "denied",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Event<'a> {
    pub request_id: Option<&'a str>,
    pub actor: Option<&'a Principal>,
    pub action: &'a str,
    pub project_id: Option<&'a str>,
    pub object_id: Option<&'a str>,
    pub reason: Option<&'a str>,
    /// The binding whose credential made the request, when `actor` acted
    /// through a device.
    pub device_id: Option<&'a str>,
}

/// Records an event done with a device credential: the actor is the device
/// (`actor_kind = 'device'`, `device_id` = binding), on behalf of
/// `user_id`. `event.actor` is ignored.
pub fn record_device(
    conn: &Connection,
    event: &Event<'_>,
    user_id: &str,
    binding_id: &str,
    outcome: Outcome,
) -> rusqlite::Result<()> {
    conn.execute(
        &format!(
            "INSERT INTO audit (at_utc, request_id, actor_kind, actor_id, device_id, action, project_id, object_id, result, reason)
             VALUES ({NOW}, ?1, 'device', ?2, ?3, ?4, ?5, ?6, ?7, ?8)"
        ),
        params![
            event.request_id,
            user_id,
            binding_id,
            event.action,
            event.project_id,
            event.object_id,
            outcome.as_str(),
            event.reason,
        ],
    )?;
    Ok(())
}

pub fn record(conn: &Connection, event: &Event<'_>, outcome: Outcome) -> rusqlite::Result<()> {
    let (kind, actor_id) = match event.actor {
        Some(principal) if event.device_id.is_some() => {
            ("device", Some(principal.user_id.as_str()))
        }
        Some(principal) => ("user", Some(principal.user_id.as_str())),
        None => ("anonymous", None),
    };
    conn.execute(
        &format!(
            "INSERT INTO audit (at_utc, request_id, actor_kind, actor_id, action, project_id, object_id, result, reason, device_id)
             VALUES ({NOW}, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"
        ),
        params![
            event.request_id,
            kind,
            actor_id,
            event.action,
            event.project_id,
            event.object_id,
            outcome.as_str(),
            event.reason,
            event.device_id,
        ],
    )?;
    Ok(())
}
