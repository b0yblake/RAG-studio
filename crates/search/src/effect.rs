//! Rule versions in effect, decided before ranking (K03).
//!
//! A document that carries approved rule versions (`rule_versions`) stays
//! in scope only while one of them is in effect at `now`: inside its UTC
//! interval `[from, to)` and not superseded. A version is superseded as
//! soon as a version that replaces it has been published at least once (it
//! may since have been withdrawn, or be hidden from this caller or this
//! channel) and has reached its own start. So a withdrawn replacement never
//! brings the old rule back, and a replacement the caller may not see still
//! retires the old one without being revealed.
//!
//! Supersession is decided over every version of the project, whatever the
//! caller may read; what the caller then sees is filtered by the scope.
//! A document whose required exceptions are not all visible is hidden with
//! them (the whole group or nothing). Two visible documents with versions
//! of the same key both in effect are in conflict.

use std::collections::{HashMap, HashSet};

use rag_store::rusqlite::{self, Connection};

use crate::scope::VisibleDoc;

/// Groups among the documents left in scope.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Relations {
    /// Exceptions that must be shown with a document.
    pub requires: HashMap<String, Vec<String>>,
    /// Visible documents carrying a version of the same rule, also in
    /// effect, with no supersedes link.
    pub conflicts: HashMap<String, Vec<String>>,
}

/// Why a published document that carries a rule is, or is not, what a
/// search serves this caller now. For people who look at the library: the
/// tools of an AI never say it (K03).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    InEffect,
    /// Its interval has not started.
    Scheduled,
    /// Its interval is over.
    Expired,
    /// Another document took its place. Name it only to people who may see
    /// that document; to others it is [`Self::Withheld`].
    Replaced {
        by: String,
    },
    /// Not served, for a reason this caller may not be told.
    Withheld,
}

/// The standing of every document of the project that carries a rule, for
/// the caller `served` was computed for (the documents in their scope).
pub fn standings(
    conn: &Connection,
    project_id: &str,
    now: &str,
    served: &HashSet<&str>,
) -> rusqlite::Result<HashMap<String, Standing>> {
    let versions = load(conn, project_id)?;
    if versions.is_empty() {
        return Ok(HashMap::new());
    }
    let published = published_ever(conn, project_id)?;
    let mut out: HashMap<String, Standing> = HashMap::new();
    for v in &versions {
        let standing = if served.contains(v.document_id.as_str()) {
            Standing::InEffect
        } else if let Some(by) = replacement(&versions, &published, now, v) {
            Standing::Replaced {
                by: by.document_id.clone(),
            }
        } else if v.from.as_str() > now {
            Standing::Scheduled
        } else if v.to.as_deref().is_some_and(|to| to <= now) {
            Standing::Expired
        } else {
            Standing::Withheld
        };
        out.entry(v.document_id.clone()).or_insert(standing);
    }
    Ok(out)
}

/// The version that has taken the place of `v` at `now`: published at least
/// once and started.
fn replacement<'a>(
    versions: &'a [Version],
    published: &HashSet<String>,
    now: &str,
    v: &Version,
) -> Option<&'a Version> {
    versions.iter().find(|w| {
        w.supersedes.as_deref() == Some(v.id.as_str())
            && published.contains(&w.document_id)
            && w.from.as_str() <= now
    })
}

struct Version {
    id: String,
    key: (String, String),
    document_id: String,
    from: String,
    to: Option<String>,
    supersedes: Option<String>,
}

fn load(conn: &Connection, project_id: &str) -> rusqlite::Result<Vec<Version>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, rule_id, scope, document_id, effective_from, effective_to, supersedes_id
         FROM rule_versions WHERE project_id = ?1 ORDER BY id",
    )?;
    let rows = stmt.query_map([project_id], |row| {
        Ok(Version {
            id: row.get(0)?,
            key: (row.get(1)?, row.get(2)?),
            document_id: row.get(3)?,
            from: row.get(4)?,
            to: row.get(5)?,
            supersedes: row.get(6)?,
        })
    })?;
    rows.collect()
}

fn published_ever(conn: &Connection, project_id: &str) -> rusqlite::Result<HashSet<String>> {
    let mut stmt = conn.prepare_cached(
        "SELECT DISTINCT r.document_id FROM revisions r
         JOIN documents d ON d.id = r.document_id WHERE d.project_id = ?1",
    )?;
    let rows = stmt.query_map([project_id], |row| row.get(0))?;
    rows.collect()
}

fn requires(conn: &Connection, project_id: &str) -> rusqlite::Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT q.rule_version_id, q.required_document_id FROM rule_requires q
         JOIN rule_versions v ON v.id = q.rule_version_id WHERE v.project_id = ?1",
    )?;
    let rows = stmt.query_map([project_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    rows.collect()
}

/// Keeps the documents whose rules are in effect at `now` (UTC,
/// `YYYY-MM-DDTHH:MM:SSZ`) and returns their groups.
pub fn apply(
    conn: &Connection,
    project_id: &str,
    now: &str,
    docs: Vec<VisibleDoc>,
) -> rusqlite::Result<(Vec<VisibleDoc>, Relations)> {
    let versions = load(conn, project_id)?;
    if versions.is_empty() {
        return Ok((docs, Relations::default()));
    }
    let published = published_ever(conn, project_id)?;
    let in_effect: Vec<&Version> = versions
        .iter()
        .filter(|v| {
            v.from.as_str() <= now
                && v.to.as_deref().is_none_or(|to| now < to)
                && replacement(&versions, &published, now, v).is_none()
        })
        .collect();
    let carriers: HashSet<&str> = versions.iter().map(|v| v.document_id.as_str()).collect();
    let effective_docs: HashSet<&str> = in_effect.iter().map(|v| v.document_id.as_str()).collect();
    let mut kept: Vec<VisibleDoc> = docs
        .into_iter()
        .filter(|doc| {
            !carriers.contains(doc.document_id.as_str())
                || effective_docs.contains(doc.document_id.as_str())
        })
        .collect();

    let effective_ids: HashSet<&str> = in_effect.iter().map(|v| v.id.as_str()).collect();
    let owner: HashMap<&str, &str> = versions
        .iter()
        .map(|v| (v.id.as_str(), v.document_id.as_str()))
        .collect();
    let mut needed: HashMap<String, Vec<String>> = HashMap::new();
    for (version, required) in requires(conn, project_id)? {
        if !effective_ids.contains(version.as_str()) {
            continue;
        }
        if let Some(doc) = owner.get(version.as_str()) {
            let list = needed.entry((*doc).to_owned()).or_default();
            if !list.contains(&required) {
                list.push(required);
            }
        }
    }
    // The whole group or nothing, until no document loses an exception.
    loop {
        let visible: HashSet<String> = kept.iter().map(|d| d.document_id.clone()).collect();
        let before = kept.len();
        kept.retain(|doc| {
            needed
                .get(&doc.document_id)
                .is_none_or(|list| list.iter().all(|d| visible.contains(d)))
        });
        if kept.len() == before {
            break;
        }
    }

    let visible: HashSet<&str> = kept.iter().map(|d| d.document_id.as_str()).collect();
    let mut relations = Relations::default();
    for (doc, list) in needed {
        if visible.contains(doc.as_str()) && !list.is_empty() {
            relations.requires.insert(doc, list);
        }
    }
    for a in &in_effect {
        for b in &in_effect {
            if a.key == b.key
                && a.document_id != b.document_id
                && visible.contains(a.document_id.as_str())
                && visible.contains(b.document_id.as_str())
            {
                let list = relations
                    .conflicts
                    .entry(a.document_id.clone())
                    .or_default();
                if !list.contains(&b.document_id) {
                    list.push(b.document_id.clone());
                }
            }
        }
    }
    Ok((kept, relations))
}
