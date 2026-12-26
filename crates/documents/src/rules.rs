//! Approved rule relations across documents (L03-T04, K03).
//!
//! A project admin declares that a document carries a version of a rule
//! `(rule_id, scope)`, effective over the UTC interval `[from, to)`, which
//! version it supersedes and which exception documents must be shown with
//! it. Nothing is extracted from the text. Search then picks the versions
//! in effect before ranking (`rag-search`). People declare them through the
//! profile of a document ([`crate::profiles`], L12); [`approve`] writes one
//! directly, for data brought in and for tests.
//!
//! Relations are refused when they would be a cycle, point outside the
//! project, be ambiguous (another key, or a version already superseded),
//! depend on an exception that is not published, or conflict with another
//! approved version of the same key over an overlapping interval without a
//! supersedes link. `migrated` versions record unresolved data brought in
//! from elsewhere: they skip the conflict check and search reports their
//! conflicts as `conflict`.
//!
//! Relations are bound to the document (its published head), not yet to a
//! revision or a range of lines; see ADR 0005 §7.

use std::collections::HashSet;

use rag_auth::Principal;
use rag_auth::audit::{self, Event, Outcome};
use rag_auth::policy::Action;
use rag_index::fold::composed;
use rag_store::rusqlite::{self, Connection, OptionalExtension, Transaction, params};

use crate::service::{allow_write, load_document};
use crate::{DocError, DocResult, NOW, new_id};

/// Longest rule id or scope, in characters.
pub const MAX_KEY_CHARS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Reviewed and approved by a project admin.
    Approved,
    /// Imported as is; conflicts are reported, not refused.
    Migrated,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::Migrated => "migrated",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct NewRuleVersion<'a> {
    pub rule_id: &'a str,
    pub scope: &'a str,
    pub document_id: &'a str,
    /// UTC, `YYYY-MM-DDTHH:MM:SSZ`.
    pub effective_from: &'a str,
    pub effective_to: Option<&'a str>,
    /// The rule version this one replaces.
    pub supersedes: Option<&'a str>,
    /// Exception documents that must be shown with this version.
    pub requires: &'a [&'a str],
    pub origin: Origin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleVersionView {
    pub id: String,
    pub project_id: String,
    pub rule_id: String,
    pub scope: String,
    pub document_id: String,
    pub effective_from: String,
    pub effective_to: Option<String>,
    pub supersedes_id: Option<String>,
    pub requires: Vec<String>,
    pub origin: String,
}

/// `YYYY-MM-DDTHH:MM:SSZ` with plausible fields, so that text order is time
/// order.
pub fn is_utc_second(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 20 {
        return false;
    }
    let digits = |range: std::ops::Range<usize>| bytes[range].iter().all(u8::is_ascii_digit);
    let shape = digits(0..4)
        && bytes[4] == b'-'
        && digits(5..7)
        && bytes[7] == b'-'
        && digits(8..10)
        && bytes[10] == b'T'
        && digits(11..13)
        && bytes[13] == b':'
        && digits(14..16)
        && bytes[16] == b':'
        && digits(17..19)
        && bytes[19] == b'Z';
    if !shape {
        return false;
    }
    let number = |range: std::ops::Range<usize>| value[range].parse::<u32>().unwrap_or(99);
    let year = value[0..4].parse::<u32>().unwrap_or(0);
    let days = match number(5..7) {
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        1..=12 => 31,
        _ => return false,
    };
    (1..=days).contains(&number(8..10))
        && number(11..13) <= 23
        && number(14..16) <= 59
        && number(17..19) <= 59
}

pub(crate) fn valid_key(value: &str) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty()
        && trimmed == value
        && value.chars().count() <= MAX_KEY_CHARS
        && !value.chars().any(char::is_control)
}

pub(crate) struct Version {
    pub(crate) id: String,
    pub(crate) rule_id: String,
    pub(crate) scope: String,
    pub(crate) document_id: String,
    from: String,
    to: Option<String>,
    supersedes: Option<String>,
    origin: String,
}

pub(crate) fn versions(conn: &Connection, project_id: &str) -> rusqlite::Result<Vec<Version>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, rule_id, scope, document_id, effective_from, effective_to, supersedes_id, origin
         FROM rule_versions WHERE project_id = ?1",
    )?;
    let rows = stmt.query_map([project_id], |row| {
        Ok(Version {
            id: row.get(0)?,
            rule_id: row.get(1)?,
            scope: row.get(2)?,
            document_id: row.get(3)?,
            from: row.get(4)?,
            to: row.get(5)?,
            supersedes: row.get(6)?,
            origin: row.get(7)?,
        })
    })?;
    rows.collect()
}

/// Ids reachable from `start` through `supersedes` (the versions it
/// replaces, directly or not), with `start` itself.
fn chain<'a>(all: &'a [Version], start: &'a str) -> Vec<&'a str> {
    let mut out = vec![start];
    let mut current = start;
    while let Some(next) = all
        .iter()
        .find(|v| v.id == current)
        .and_then(|v| v.supersedes.as_deref())
    {
        if out.contains(&next) {
            break;
        }
        out.push(next);
        current = next;
    }
    out
}

fn overlaps(a_from: &str, a_to: Option<&str>, b_from: &str, b_to: Option<&str>) -> bool {
    a_to.is_none_or(|to| b_from < to) && b_to.is_none_or(|to| a_from < to)
}

/// Whether the document is published and active (an exception can only be
/// required once readers can be shown it).
fn published_active(
    conn: &Connection,
    project_id: &str,
    document_id: &str,
) -> rusqlite::Result<bool> {
    Ok(load_document(conn, project_id, document_id)?
        .is_some_and(|doc| doc.state == "active" && doc.head_revision_id.is_some()))
}

/// Documents whose approved versions require `from`, transitively.
fn requires_reaches(
    conn: &Connection,
    project_id: &str,
    start: &str,
    target: &str,
) -> rusqlite::Result<bool> {
    let mut stmt = conn.prepare_cached(
        "SELECT q.required_document_id FROM rule_requires q
         JOIN rule_versions v ON v.id = q.rule_version_id
         WHERE v.project_id = ?1 AND v.document_id = ?2",
    )?;
    let mut seen = HashSet::new();
    let mut todo = vec![start.to_owned()];
    while let Some(doc) = todo.pop() {
        if doc == target {
            return Ok(true);
        }
        if !seen.insert(doc.clone()) {
            continue;
        }
        let next = stmt
            .query_map(params![project_id, doc], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        todo.extend(next);
    }
    Ok(false)
}

/// Approved versions of other documents that conflict with a version of
/// `(rule_id, scope)` on `document_id` over `[from, to)` whose supersedes
/// chain is `ancestors`.
/// A version being checked: its key, document, interval and, once stored,
/// its id.
struct Probe<'a> {
    rule_id: &'a str,
    scope: &'a str,
    document_id: &'a str,
    from: &'a str,
    to: Option<&'a str>,
    own_id: Option<&'a str>,
}

fn conflicting<'a>(
    all: &'a [Version],
    probe: &Probe<'_>,
    ancestors: &[&str],
) -> Option<&'a Version> {
    all.iter().find(|other| {
        other.origin == "approved"
            && other.rule_id == probe.rule_id
            && other.scope == probe.scope
            && other.document_id != probe.document_id
            && Some(other.id.as_str()) != probe.own_id
            && !ancestors.contains(&other.id.as_str())
            && !probe
                .own_id
                .is_some_and(|own| chain(all, &other.id).contains(&own))
            && overlaps(probe.from, probe.to, &other.from, other.to.as_deref())
    })
}

/// Records an approved (or migrated) rule version. Project admins only.
pub fn approve(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    new: &NewRuleVersion<'_>,
    request_id: Option<&str>,
) -> DocResult<RuleVersionView> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "rule.approve",
        project_id: Some(project_id),
        object_id: Some(new.document_id),
        ..Event::default()
    };
    if let Err(error) = allow_write(
        tx,
        actor,
        project_id,
        Action::ApproveRule {
            document_id: new.document_id,
        },
        &event,
    )? {
        return Ok(Err(error));
    }
    let all = versions(tx, project_id)?;
    let required = match check(tx, project_id, new, &all, None)? {
        Ok(required) => required,
        Err(error) => return Ok(Err(error)),
    };
    let id = store(tx, actor, project_id, new, &required, None)?;
    audit::record(tx, &event, Outcome::Ok)?;
    Ok(Ok(
        view(tx, &id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?
    ))
}

/// Everything that must hold before a version is stored; `own` is the
/// stored version it takes the place of, on the same document. Returns the
/// exceptions, sorted and without repeats.
pub(crate) fn check<'a>(
    conn: &Connection,
    project_id: &str,
    new: &NewRuleVersion<'a>,
    all: &[Version],
    own: Option<&Version>,
) -> DocResult<Vec<&'a str>> {
    let own_id = own.map(|v| v.id.as_str());
    let others = || all.iter().filter(|v| Some(v.id.as_str()) != own_id);
    if !valid_key(new.rule_id) || !valid_key(new.scope) {
        return Ok(Err(DocError::Invalid("invalid_rule_key")));
    }
    if !is_utc_second(new.effective_from) || !new.effective_to.is_none_or(is_utc_second) {
        return Ok(Err(DocError::Invalid("invalid_effective_time")));
    }
    if new.effective_to.is_some_and(|to| to <= new.effective_from) {
        return Ok(Err(DocError::Invalid("invalid_effective_range")));
    }
    if load_document(conn, project_id, new.document_id)?.is_none_or(|doc| doc.state != "active") {
        return Ok(Err(DocError::Conflict("rule_target_not_found")));
    }
    // Two spellings of one key would be two rules that never meet.
    let spelled = |text: &str| composed(text).to_lowercase();
    let (rule, scope) = (spelled(new.rule_id), spelled(new.scope));
    if others().any(|v| {
        (v.rule_id != new.rule_id || v.scope != new.scope)
            && spelled(&v.rule_id) == rule
            && spelled(&v.scope) == scope
    }) {
        return Ok(Err(DocError::Conflict("rule_key_spelling")));
    }
    // A version that another one replaces keeps its key.
    if own.is_some_and(|own| {
        (own.rule_id != new.rule_id || own.scope != new.scope)
            && others().any(|v| v.supersedes.as_deref() == Some(own.id.as_str()))
    }) {
        return Ok(Err(DocError::Conflict("rule_ambiguous")));
    }
    if others().any(|v| {
        v.document_id == new.document_id && v.rule_id == new.rule_id && v.scope == new.scope
    }) {
        return Ok(Err(DocError::Conflict("rule_exists")));
    }
    let mut ancestors: Vec<&str> = Vec::new();
    if let Some(target) = new.supersedes {
        let Some(old) = others().find(|v| v.id == target) else {
            // Unknown here, or a version of another project.
            return Ok(Err(DocError::Conflict("rule_target_not_found")));
        };
        if old.rule_id != new.rule_id || old.scope != new.scope {
            return Ok(Err(DocError::Conflict("rule_ambiguous")));
        }
        if others().any(|v| v.supersedes.as_deref() == Some(target)) {
            return Ok(Err(DocError::Conflict("rule_ambiguous")));
        }
        ancestors = chain(all, &old.id);
        if ancestors.iter().any(|id| {
            all.iter()
                .any(|v| v.id == *id && v.document_id == new.document_id)
        }) {
            return Ok(Err(DocError::Conflict("rule_cycle")));
        }
    }
    let mut required: Vec<&'a str> = new.requires.to_vec();
    required.sort_unstable();
    required.dedup();
    for doc in &required {
        if *doc == new.document_id {
            return Ok(Err(DocError::Conflict("rule_cycle")));
        }
        if load_document(conn, project_id, doc)?.is_none() {
            return Ok(Err(DocError::Conflict("rule_target_not_found")));
        }
        if !published_active(conn, project_id, doc)? {
            return Ok(Err(DocError::Conflict("rule_dependency_unapproved")));
        }
        if requires_reaches(conn, project_id, doc, new.document_id)? {
            return Ok(Err(DocError::Conflict("rule_cycle")));
        }
    }
    if new.origin == Origin::Approved
        && conflicting(
            all,
            &Probe {
                rule_id: new.rule_id,
                scope: new.scope,
                document_id: new.document_id,
                from: new.effective_from,
                to: new.effective_to,
                own_id,
            },
            &ancestors,
        )
        .is_some()
    {
        return Ok(Err(DocError::Conflict("rule_conflict")));
    }
    Ok(Ok(required))
}

/// Writes a checked version: a new one, or over `own` (its id stays, so
/// the version that replaces it still names it).
pub(crate) fn store(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    new: &NewRuleVersion<'_>,
    required: &[&str],
    own: Option<&str>,
) -> rusqlite::Result<String> {
    let id = own.map_or_else(new_id, str::to_owned);
    tx.execute(
        &format!(
            "INSERT INTO rule_versions (id, project_id, rule_id, scope, document_id, effective_from,
                                        effective_to, supersedes_id, origin, approved_by, approved_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, {NOW})
             ON CONFLICT(id) DO UPDATE SET
                 rule_id = excluded.rule_id, scope = excluded.scope,
                 effective_from = excluded.effective_from, effective_to = excluded.effective_to,
                 supersedes_id = excluded.supersedes_id, origin = excluded.origin,
                 approved_by = excluded.approved_by, approved_at = excluded.approved_at"
        ),
        params![
            id,
            project_id,
            new.rule_id,
            new.scope,
            new.document_id,
            new.effective_from,
            new.effective_to,
            new.supersedes,
            new.origin.as_str(),
            actor.user_id
        ],
    )?;
    tx.execute(
        "DELETE FROM rule_requires WHERE rule_version_id = ?1",
        [&id],
    )?;
    for doc in required {
        tx.execute(
            "INSERT INTO rule_requires (rule_version_id, required_document_id) VALUES (?1, ?2)",
            params![id, doc],
        )?;
    }
    Ok(id)
}

fn view(conn: &Connection, id: &str) -> rusqlite::Result<Option<RuleVersionView>> {
    let found = conn
        .query_row(
            "SELECT id, project_id, rule_id, scope, document_id, effective_from, effective_to,
                    supersedes_id, origin
             FROM rule_versions WHERE id = ?1",
            [id],
            |row| {
                Ok(RuleVersionView {
                    id: row.get(0)?,
                    project_id: row.get(1)?,
                    rule_id: row.get(2)?,
                    scope: row.get(3)?,
                    document_id: row.get(4)?,
                    effective_from: row.get(5)?,
                    effective_to: row.get(6)?,
                    supersedes_id: row.get(7)?,
                    requires: Vec::new(),
                    origin: row.get(8)?,
                })
            },
        )
        .optional()?;
    let Some(mut found) = found else {
        return Ok(None);
    };
    let mut stmt = conn.prepare_cached(
        "SELECT required_document_id FROM rule_requires WHERE rule_version_id = ?1
         ORDER BY required_document_id",
    )?;
    found.requires = stmt
        .query_map([id], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Some(found))
}

/// Checked again when a document is published: one of its approved
/// versions conflicts with an approved version of another document (same
/// key, overlapping interval, no supersedes link). Returns the code.
pub(crate) fn publish_conflict(
    conn: &Connection,
    project_id: &str,
    document_id: &str,
) -> rusqlite::Result<Option<&'static str>> {
    let all = versions(conn, project_id)?;
    for own in all
        .iter()
        .filter(|v| v.document_id == document_id && v.origin == "approved")
    {
        let ancestors = chain(&all, &own.id);
        let probe = Probe {
            rule_id: &own.rule_id,
            scope: &own.scope,
            document_id,
            from: &own.from,
            to: own.to.as_deref(),
            own_id: Some(&own.id),
        };
        if conflicting(&all, &probe, &ancestors).is_some() {
            return Ok(Some("rule_conflict"));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_seconds_sort_as_time() {
        assert!(is_utc_second("2026-12-31T23:59:59Z"));
        assert!(is_utc_second("2027-01-01T00:00:00Z"));
        assert!(is_utc_second("2028-02-29T00:00:00Z"));
        assert!("2026-12-31T23:59:59Z" < "2027-01-01T00:00:00Z");
        for bad in [
            "2027-01-01",
            "2027-01-01T00:00:00",
            "2027-01-01T00:00:00+07:00",
            "2027-13-01T00:00:00Z",
            "2027-02-29T00:00:00Z",
            "2027-04-31T00:00:00Z",
            "2027-01-00T00:00:00Z",
            "2027-01-01T24:00:00Z",
            "2027-01-01 00:00:00Z",
            "2027-01-01T00:00:00.000Z",
        ] {
            assert!(!is_utc_second(bad), "{bad}");
        }
    }

    #[test]
    fn half_open_intervals() {
        let a = ("2026-01-01T00:00:00Z", Some("2027-01-01T00:00:00Z"));
        let b = ("2027-01-01T00:00:00Z", None);
        assert!(
            !overlaps(a.0, a.1, b.0, b.1),
            "[from, to) touch, no overlap"
        );
        assert!(overlaps(a.0, None, b.0, b.1));
    }
}
