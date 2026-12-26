//! What the caller may read now, decided before any candidate is fetched.

use std::collections::HashSet;

use rag_auth::Principal;
use rag_auth::policy::{self, Action, Decision, Role};
use rag_auth::projects::decision_error;
use rag_store::rusqlite::{self, Connection, params};
use serde::Serialize;

use crate::SearchError;
use crate::effect::{self, Relations};

/// Who the answer goes to. Web and REST sessions are `Internal`; the
/// cloud channels arrive with L05 bindings and only see documents that are
/// explicitly shared with them (default `internal_only`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Internal,
    ClaudeCloud,
    Chatgpt,
}

impl Channel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Internal => "internal",
            Self::ClaudeCloud => "claude_cloud",
            Self::Chatgpt => "chatgpt",
        }
    }
}

/// The version of a repository a published text was sent from (L11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GitMark {
    pub commit: String,
    /// Whether the file differed from that commit; absent when unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified: Option<bool>,
}

/// A published document in scope, at the revision the snapshot serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleDoc {
    pub document_id: String,
    pub revision_id: String,
    pub chunk_set_id: String,
    pub path: String,
    pub git: Option<GitMark>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub project_id: String,
    pub role: Role,
    /// The project's active snapshot (`None` before the first publish).
    pub snapshot_id: Option<String>,
    /// Sorted by path.
    pub docs: Vec<VisibleDoc>,
    /// Exceptions to show with a document, and conflicting documents
    /// (K03), all within `docs`.
    pub relations: Relations,
}

impl Scope {
    pub fn chunk_sets_json(&self) -> String {
        json_array(self.docs.iter().map(|doc| doc.chunk_set_id.as_str()))
    }

    pub fn doc_by_set(&self, chunk_set_id: &str) -> Option<&VisibleDoc> {
        self.docs
            .iter()
            .find(|doc| doc.chunk_set_id == chunk_set_id)
    }
}

/// A JSON array of strings, for `json_each(?)` parameters.
pub(crate) fn json_array<'a>(items: impl Iterator<Item = &'a str>) -> String {
    let mut out = String::from("[");
    for (i, item) in items.enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('"');
        for c in item.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                c if c.is_control() => out.push_str(&format!("\\u{:04x}", u32::from(c))),
                c => out.push(c),
            }
        }
        out.push('"');
    }
    out.push(']');
    out
}

/// Decides the caller's scope in `project_id` for `channel` at `now` (UTC,
/// `YYYY-MM-DDTHH:MM:SSZ`): access first, then the rule versions in effect.
pub fn scope(
    conn: &Connection,
    principal: &Principal,
    project_id: &str,
    channel: Channel,
    now: &str,
) -> rusqlite::Result<Result<Scope, SearchError>> {
    let role = match policy::authorize(conn, principal, project_id, Action::ViewProject)? {
        Decision::Allow { role } => role,
        decision => return Ok(Err(decision_error(decision).into())),
    };
    let (snapshot_id, cloud_channels): (Option<String>, String) = conn.query_row(
        "SELECT active_snapshot_id, cloud_channels FROM projects WHERE id = ?1",
        [project_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    // A cloud channel reads nothing until the project's admin opened it
    // (ADR 0001 §4, ADR 0007), and then only documents shared with it. A
    // closed channel answers like an empty store (seed case R12), with no
    // hint of what it cannot see.
    let project_open = channel == Channel::Internal || lists_channel(&cloud_channels, channel);
    let Some(snapshot) = snapshot_id.clone() else {
        return Ok(Ok(Scope {
            project_id: project_id.to_owned(),
            role,
            snapshot_id,
            docs: Vec::new(),
            relations: Relations::default(),
        }));
    };
    let granted: HashSet<String> = if role == Role::ProjectAdmin {
        HashSet::new()
    } else {
        policy::granted_documents(conn, project_id, &principal.user_id)?
    };
    let mut stmt = conn.prepare_cached(
        "SELECT e.document_id, e.revision_id, e.chunk_set_id, d.path, d.restricted,
                d.classification, d.allowed_channels, r.git_commit, r.git_modified
         FROM snapshot_entries e
         JOIN documents d ON d.id = e.document_id
         JOIN revisions r ON r.id = e.revision_id
         WHERE e.snapshot_id = ?1 AND d.project_id = ?2
           AND d.state = 'active' AND d.head_revision_id = e.revision_id
         ORDER BY d.path, d.id",
    )?;
    let rows = stmt.query_map(params![snapshot, project_id], |row| {
        Ok((
            VisibleDoc {
                document_id: row.get(0)?,
                revision_id: row.get(1)?,
                chunk_set_id: row.get(2)?,
                path: row.get(3)?,
                git: match row.get(7)? {
                    Some(commit) => Some(GitMark {
                        commit,
                        modified: row.get(8)?,
                    }),
                    None => None,
                },
            },
            row.get::<_, i64>(4)? == 1,
            row.get::<_, String>(5)?,
            row.get::<_, String>(6)?,
        ))
    })?;
    let mut docs = Vec::new();
    for row in rows {
        let (doc, restricted, classification, channels) = row?;
        if restricted && role != Role::ProjectAdmin && !granted.contains(&doc.document_id) {
            continue;
        }
        if !project_open || !channel_allows(channel, &classification, &channels) {
            continue;
        }
        docs.push(doc);
    }
    let (docs, relations) = effect::apply(conn, project_id, now, docs)?;
    Ok(Ok(Scope {
        project_id: project_id.to_owned(),
        role,
        snapshot_id,
        docs,
        relations,
    }))
}

/// `internal_only` documents never reach a cloud channel; `cloud_allowed`
/// ones only the channels listed for them.
fn channel_allows(channel: Channel, classification: &str, allowed: &str) -> bool {
    match channel {
        Channel::Internal => true,
        cloud => classification == "cloud_allowed" && lists_channel(allowed, cloud),
    }
}

/// Whether a stored JSON array of channel names names `channel`.
fn lists_channel(json: &str, channel: Channel) -> bool {
    json.contains(&format!("\"{}\"", channel.as_str()))
}
