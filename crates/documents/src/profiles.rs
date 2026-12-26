//! The profile of a document (L12-T01, K03, ADR 0014): what kind of
//! knowledge it is, who answers for it, where it comes from, when it is in
//! effect, which document it replaces and which exceptions go with it.
//!
//! A person who may write the document proposes a profile; a project admin
//! approves or rejects it. Only an approved one reaches search, as the rule
//! version of [`crate::rules`]: one per document, whose rule id is the
//! profile's code. Everything is checked when it is proposed and again when
//! it is approved. Nothing is read out of the document's text.
//!
//! While a proposal waits, and for a document with a kind that has no
//! approved profile yet, publishing is refused ([`needs_approval`]):
//! otherwise a rule meant for next year would be in effect today. A
//! document nobody gave a kind works as before.
//!
//! A profile may name documents its reader cannot see. They are left out of
//! what that person is shown, and kept when that person proposes a change.

use std::collections::HashMap;

use rag_auth::audit::{self, Event, Outcome};
use rag_auth::policy::{self, Action, Role};
use rag_auth::{AuthError, Principal};
use rag_index::fold::composed;
use rag_store::rusqlite::{self, Connection, OptionalExtension, Transaction, params};

use crate::publish::MAX_REASON_CHARS;
use crate::rules::{self, NewRuleVersion, Version};
use crate::service::{allow_write, deny, load_document, visible_document};
use crate::{DocError, DocResult, IfMatch, NOW, new_id, sha256_hex};

/// Longest code, in characters.
pub const MAX_CODE_CHARS: usize = 40;
/// Longest source or list of tests, in characters.
pub const MAX_TEXT_CHARS: usize = 1000;
/// Most documents one relation may name.
pub const MAX_LINKS: usize = 20;
/// Most earlier profiles shown.
const MAX_HISTORY: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Business,
    Api,
    Adr,
    Bug,
    Uat,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Business => "business",
            Self::Api => "api",
            Self::Adr => "adr",
            Self::Bug => "bug",
            Self::Uat => "uat",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::Business, Self::Api, Self::Adr, Self::Bug, Self::Uat]
            .into_iter()
            .find(|kind| kind.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct NewProfile<'a> {
    pub kind: Kind,
    /// The rule id people quote, e.g. `PAY-RET-01`.
    pub code: &'a str,
    /// Whom or what it applies to.
    pub scope: &'a str,
    /// `None`: the person proposing.
    pub owner_id: Option<&'a str>,
    /// Where the knowledge comes from: a ticket, a decision, a contract.
    pub source: &'a str,
    /// Tests that prove it, by name.
    pub tests: &'a str,
    /// UTC, `YYYY-MM-DDTHH:MM:SSZ`; in effect on `[from, to)`.
    pub effective_from: &'a str,
    pub effective_to: Option<&'a str>,
    /// The document this one replaces.
    pub supersedes: Option<&'a str>,
    /// Exceptions that must be shown with it.
    pub requires: &'a [String],
    /// Published documents it was checked against.
    pub checked: &'a [String],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision<'a> {
    Approve,
    Reject {
        reason: &'a str,
    },
    /// Takes the proposal back (anyone who may write the document).
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub user_id: String,
    pub name: String,
    /// Still an active member of the project.
    pub active: bool,
}

/// Another document, as far as the caller may see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub document_id: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedSource {
    pub document: Named,
    pub revision_id: String,
    /// Whether that revision is still the published one.
    pub current: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileView {
    pub id: String,
    pub kind: String,
    pub code: String,
    pub scope: String,
    pub owner: Person,
    pub source: String,
    pub tests: String,
    pub effective_from: String,
    pub effective_to: Option<String>,
    pub supersedes: Option<Named>,
    pub requires: Vec<Named>,
    pub checked: Vec<CheckedSource>,
    /// `proposed`, `approved`, `replaced`, `rejected` or `cancelled`.
    pub state: String,
    pub proposed_by: String,
    pub proposed_at: String,
    pub decided_by: Option<String>,
    pub decided_at: Option<String>,
    pub reason: Option<String>,
}

/// A document that replaces this one, and from when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replacement {
    pub document: Named,
    pub from: String,
    pub published: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub document_id: String,
    pub path: String,
    /// Names the profile and the proposal it shows; for `If-Match`.
    pub etag: String,
    pub kind: Option<String>,
    pub approved: Option<ProfileView>,
    /// For people who may write the document.
    pub proposed: Option<ProfileView>,
    /// Earlier profiles, newest first; for people who may write it.
    pub history: Vec<ProfileView>,
    pub replaced_by: Option<Replacement>,
    /// Documents that must be shown with this one as their exception.
    pub required_by: Vec<Named>,
    pub can_propose: bool,
    pub can_decide: bool,
}

/// One line about a document's profile, for the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub code: String,
    pub scope: String,
    pub owner: Person,
    pub effective_from: String,
    pub effective_to: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Standing {
    pub approved: Option<Summary>,
    /// A proposal waits for a decision.
    pub pending: Option<Summary>,
}

// ------------------------------------------------------------- reading ----

fn id_in_state(
    conn: &Connection,
    document_id: &str,
    state: &str,
) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT id FROM profiles WHERE document_id = ?1 AND state = ?2",
        [document_id, state],
        |row| row.get(0),
    )
    .optional()
}

fn etag_of(document_id: &str, approved: Option<&str>, proposed: Option<&str>) -> String {
    let named = format!(
        "profile\n{document_id}\n{}\n{}",
        approved.unwrap_or("-"),
        proposed.unwrap_or("-")
    );
    sha256_hex(named.as_bytes())[..32].to_owned()
}

fn person(conn: &Connection, project_id: &str, user_id: &str) -> rusqlite::Result<Person> {
    let (name, status): (String, String) = conn.query_row(
        "SELECT display_name, status FROM users WHERE id = ?1",
        [user_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let member = policy::effective_role(conn, user_id, project_id)?.is_some();
    Ok(Person {
        user_id: user_id.to_owned(),
        name,
        active: status == "active" && member,
    })
}

/// The document, if the caller may see it.
fn named(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    document_id: &str,
) -> rusqlite::Result<Option<Named>> {
    Ok(visible_document(conn, actor, project_id, document_id)?
        .ok()
        .map(|(doc, _)| Named {
            document_id: doc.id,
            path: doc.path,
        }))
}

struct Link {
    relation: String,
    document_id: String,
    revision_id: Option<String>,
}

fn links(conn: &Connection, profile_id: &str) -> rusqlite::Result<Vec<Link>> {
    let mut stmt = conn.prepare_cached(
        "SELECT l.relation, l.document_id, l.revision_id FROM profile_links l
         JOIN documents d ON d.id = l.document_id
         WHERE l.profile_id = ?1 ORDER BY d.path COLLATE NOCASE, l.document_id",
    )?;
    let rows = stmt.query_map([profile_id], |row| {
        Ok(Link {
            relation: row.get(0)?,
            document_id: row.get(1)?,
            revision_id: row.get(2)?,
        })
    })?;
    rows.collect()
}

fn view(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    profile_id: &str,
) -> rusqlite::Result<ProfileView> {
    let (mut found, owner_id) = conn.query_row(
        "SELECT p.kind, p.code, p.scope, p.owner_id, p.source, p.tests, p.effective_from,
                p.effective_to, p.state, a.display_name, p.proposed_at, b.display_name,
                p.decided_at, p.reason
         FROM profiles p JOIN users a ON a.id = p.proposed_by
         LEFT JOIN users b ON b.id = p.decided_by WHERE p.id = ?1",
        [profile_id],
        |row| {
            Ok((
                ProfileView {
                    id: profile_id.to_owned(),
                    kind: row.get(0)?,
                    code: row.get(1)?,
                    scope: row.get(2)?,
                    owner: Person {
                        user_id: String::new(),
                        name: String::new(),
                        active: false,
                    },
                    source: row.get(4)?,
                    tests: row.get(5)?,
                    effective_from: row.get(6)?,
                    effective_to: row.get(7)?,
                    supersedes: None,
                    requires: Vec::new(),
                    checked: Vec::new(),
                    state: row.get(8)?,
                    proposed_by: row.get(9)?,
                    proposed_at: row.get(10)?,
                    decided_by: row.get(11)?,
                    decided_at: row.get(12)?,
                    reason: row.get(13)?,
                },
                row.get::<_, String>(3)?,
            ))
        },
    )?;
    found.owner = person(conn, project_id, &owner_id)?;
    for link in links(conn, profile_id)? {
        // A document the caller may not see is left out without a trace.
        let Some(document) = named(conn, actor, project_id, &link.document_id)? else {
            continue;
        };
        match (link.relation.as_str(), link.revision_id) {
            ("supersedes", _) => found.supersedes = Some(document),
            ("requires", _) => found.requires.push(document),
            (_, Some(revision_id)) => {
                let current = is_current(conn, project_id, &link.document_id, &revision_id)?;
                found.checked.push(CheckedSource {
                    document,
                    revision_id,
                    current,
                });
            }
            _ => {}
        }
    }
    Ok(found)
}

fn is_current(
    conn: &Connection,
    project_id: &str,
    document_id: &str,
    revision_id: &str,
) -> rusqlite::Result<bool> {
    Ok(
        load_document(conn, project_id, document_id)?.is_some_and(|doc| {
            doc.state == "active" && doc.head_revision_id.as_deref() == Some(revision_id)
        }),
    )
}

/// The profile of a document, what waits for a decision and how the
/// document relates to others, as far as the caller may see.
pub fn report(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    document_id: &str,
) -> DocResult<Report> {
    let (doc, role) = match visible_document(conn, actor, project_id, document_id)? {
        Ok(found) => found,
        Err(error) => return Ok(Err(error)),
    };
    let writer = policy::authorize(
        conn,
        actor,
        project_id,
        Action::WriteDocument {
            document_id: Some(document_id),
        },
    )?
    .is_allowed();
    let approved = id_in_state(conn, document_id, "approved")?;
    // Readers are not told that a proposal waits, not even by the tag.
    let proposed = if writer {
        id_in_state(conn, document_id, "proposed")?
    } else {
        None
    };
    let etag = etag_of(document_id, approved.as_deref(), proposed.as_deref());
    let show = |id: &str| view(conn, actor, project_id, id);

    let mut history = Vec::new();
    if writer {
        let mut stmt = conn.prepare_cached(
            "SELECT id FROM profiles WHERE document_id = ?1
               AND state IN ('replaced', 'rejected', 'cancelled')
             ORDER BY proposed_at DESC, rowid DESC LIMIT ?2",
        )?;
        let ids = stmt
            .query_map(params![document_id, MAX_HISTORY as i64], |row| {
                row.get::<_, String>(0)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for id in ids {
            history.push(show(&id)?);
        }
    }

    let replacement: Option<(String, String, bool)> = conn
        .query_row(
            "SELECT w.document_id, w.effective_from,
                    EXISTS (SELECT 1 FROM revisions r WHERE r.document_id = w.document_id)
             FROM rule_versions v JOIN rule_versions w ON w.supersedes_id = v.id
             WHERE v.document_id = ?1 AND v.project_id = ?2
             ORDER BY w.effective_from LIMIT 1",
            [document_id, project_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get::<_, i64>(2)? == 1)),
        )
        .optional()?;
    let replaced_by = match replacement {
        Some((id, from, published)) => {
            named(conn, actor, project_id, &id)?.map(|document| Replacement {
                document,
                from,
                published,
            })
        }
        None => None,
    };
    let mut stmt = conn.prepare_cached(
        "SELECT DISTINCT v.document_id FROM rule_requires q
         JOIN rule_versions v ON v.id = q.rule_version_id
         JOIN documents d ON d.id = v.document_id
         WHERE q.required_document_id = ?1 AND v.project_id = ?2 AND d.state = 'active'
         ORDER BY d.path COLLATE NOCASE",
    )?;
    let users = stmt
        .query_map([document_id, project_id], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut required_by = Vec::new();
    for id in users {
        required_by.extend(named(conn, actor, project_id, &id)?);
    }

    let active = doc.state == "active";
    Ok(Ok(Report {
        etag,
        kind: doc.kind,
        approved: approved.as_deref().map(show).transpose()?,
        proposed: proposed.as_deref().map(show).transpose()?,
        history,
        replaced_by,
        required_by,
        can_propose: active && writer,
        can_decide: active && role == Role::ProjectAdmin,
        document_id: doc.id,
        path: doc.path,
    }))
}

/// Profiles of every document of a project, for a list whose rows the
/// caller already filtered by access. `pending` is for people who may write
/// the document; the caller drops it for others.
pub fn standings(
    conn: &Connection,
    project_id: &str,
) -> rusqlite::Result<HashMap<String, Standing>> {
    let mut stmt = conn.prepare_cached(
        "SELECT p.document_id, p.state, p.code, p.scope, p.owner_id, p.effective_from,
                p.effective_to
         FROM profiles p JOIN documents d ON d.id = p.document_id
         WHERE d.project_id = ?1 AND p.state IN ('approved', 'proposed')",
    )?;
    let rows = stmt
        .query_map([project_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut people: HashMap<String, Person> = HashMap::new();
    let mut out: HashMap<String, Standing> = HashMap::new();
    for (document_id, state, code, scope, owner_id, effective_from, effective_to) in rows {
        let owner = match people.get(&owner_id) {
            Some(known) => known.clone(),
            None => {
                let found = person(conn, project_id, &owner_id)?;
                people.insert(owner_id, found.clone());
                found
            }
        };
        let summary = Summary {
            code,
            scope,
            owner,
            effective_from,
            effective_to,
        };
        let entry = out.entry(document_id).or_default();
        if state == "approved" {
            entry.approved = Some(summary);
        } else {
            entry.pending = Some(summary);
        }
    }
    Ok(out)
}

/// Why the document may not be published yet: `approval_pending` while a
/// proposal waits, `approval_required` when it has a kind and no approved
/// profile. Asked when a publication is requested and again when it is
/// activated.
pub(crate) fn needs_approval(
    conn: &Connection,
    document_id: &str,
) -> rusqlite::Result<Option<&'static str>> {
    if id_in_state(conn, document_id, "proposed")?.is_some() {
        return Ok(Some("approval_pending"));
    }
    let typed: bool = conn.query_row(
        "SELECT kind IS NOT NULL FROM documents WHERE id = ?1",
        [document_id],
        |row| row.get(0),
    )?;
    if typed && id_in_state(conn, document_id, "approved")?.is_none() {
        return Ok(Some("approval_required"));
    }
    Ok(None)
}

// ------------------------------------------------------------- writing ----

/// Records what a new document is (it was started from a template), in the
/// transaction that creates it.
pub fn declare_kind(tx: &Transaction<'_>, document_id: &str, kind: Kind) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE documents SET kind = ?2 WHERE id = ?1",
        [document_id, kind.as_str()],
    )?;
    Ok(())
}

fn valid_code(code: &str) -> bool {
    (2..=MAX_CODE_CHARS).contains(&code.len())
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && code
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric())
        && code
            .bytes()
            .last()
            .is_some_and(|b| b.is_ascii_alphanumeric())
}

/// A free text of a profile, tidied: composed accents, LF, no outer space.
fn text(value: &str) -> Option<String> {
    let value = composed(value.trim()).replace("\r\n", "\n");
    let plain = value.chars().all(|c| c == '\n' || !c.is_control());
    (plain && value.chars().count() <= MAX_TEXT_CHARS).then_some(value)
}

/// What a profile says, ready to be stored.
struct Fields {
    code: String,
    scope: String,
    source: String,
    tests: String,
}

fn fields(new: &NewProfile<'_>) -> Result<Fields, DocError> {
    let invalid = |code| Err(DocError::Invalid(code));
    let code = new.code.trim().to_owned();
    if !valid_code(&code) {
        return invalid("invalid_code");
    }
    let scope = composed(&new.scope.split_whitespace().collect::<Vec<_>>().join(" "));
    if !rules::valid_key(&scope) {
        return invalid("invalid_scope");
    }
    let (Some(source), Some(tests)) = (text(new.source), text(new.tests)) else {
        return invalid("invalid_text");
    };
    if source.is_empty() {
        return invalid("source_required");
    }
    if new.requires.len() > MAX_LINKS || new.checked.len() > MAX_LINKS {
        return invalid("too_many_links");
    }
    // A verified bug names what it was checked against and what keeps it
    // from coming back (L12-T03).
    if new.kind == Kind::Bug && new.checked.is_empty() {
        return invalid("checked_required");
    }
    if new.kind == Kind::Bug && tests.is_empty() {
        return invalid("tests_required");
    }
    Ok(Fields {
        code,
        scope,
        source,
        tests,
    })
}

/// The version of the rule a document carries, when it has one: a profile
/// keeps a single one per document.
fn own_version<'a>(all: &'a [Version], document_id: &str) -> Result<Option<&'a Version>, DocError> {
    let mut mine = all.iter().filter(|v| v.document_id == document_id);
    match (mine.next(), mine.next()) {
        (first, None) => Ok(first),
        _ => Err(DocError::Conflict("rule_several")),
    }
}

/// The rule version a profile stands for.
struct Wanted<'a> {
    code: &'a str,
    scope: &'a str,
    document_id: &'a str,
    from: &'a str,
    to: Option<&'a str>,
    /// The document it replaces.
    supersedes: Option<&'a str>,
    requires: &'a [&'a str],
}

/// Checks the rule version a profile stands for, and writes it when
/// `approver` is given.
fn settle(
    tx: &Transaction<'_>,
    project_id: &str,
    wanted: &Wanted<'_>,
    approver: Option<&Principal>,
) -> DocResult<()> {
    let all = rules::versions(tx, project_id)?;
    let own = match own_version(&all, wanted.document_id) {
        Ok(own) => own,
        Err(error) => return Ok(Err(error)),
    };
    let target = match wanted.supersedes {
        None => None,
        Some(old) => {
            let found = all.iter().find(|v| {
                v.document_id == old && v.rule_id == wanted.code && v.scope == wanted.scope
            });
            match found {
                Some(version) => Some(version.id.as_str()),
                None => return Ok(Err(DocError::Conflict("replaced_has_other_code"))),
            }
        }
    };
    let new = NewRuleVersion {
        rule_id: wanted.code,
        scope: wanted.scope,
        document_id: wanted.document_id,
        effective_from: wanted.from,
        effective_to: wanted.to,
        supersedes: target,
        requires: wanted.requires,
        origin: rules::Origin::Approved,
    };
    let required = match rules::check(tx, project_id, &new, &all, own)? {
        Ok(required) => required,
        Err(error) => return Ok(Err(error)),
    };
    if let Some(approver) = approver {
        let own = own.map(|v| v.id.as_str());
        rules::store(tx, approver, project_id, &new, &required, own)?;
    }
    Ok(Ok(()))
}

/// Documents of a relation in the profile a proposal starts from that its
/// author cannot see: they stay in the new one.
fn unseen(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    base: Option<&str>,
    relation: &str,
) -> rusqlite::Result<Vec<String>> {
    let Some(base) = base else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for link in links(conn, base)? {
        if link.relation == relation && named(conn, actor, project_id, &link.document_id)?.is_none()
        {
            out.push(link.document_id);
        }
    }
    Ok(out)
}

/// Proposes a profile for a document. `if_match` names the profile and the
/// proposal the caller saw: a proposal made meanwhile is never overwritten
/// unseen. The one that waited, if any, is closed.
#[allow(clippy::too_many_arguments)]
pub fn propose(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    document_id: &str,
    if_match: &IfMatch,
    new: &NewProfile<'_>,
    request_id: Option<&str>,
) -> DocResult<Report> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "profile.propose",
        project_id: Some(project_id),
        object_id: Some(document_id),
        ..Event::default()
    };
    let write = Action::WriteDocument {
        document_id: Some(document_id),
    };
    let role = match allow_write(tx, actor, project_id, write, &event)? {
        Ok(role) => role,
        Err(error) => return Ok(Err(error)),
    };
    let Some(doc) = load_document(tx, project_id, document_id)? else {
        return Ok(Err(AuthError::NotFound.into()));
    };
    if doc.state != "active" {
        return Ok(Err(DocError::Conflict("document_withdrawn")));
    }
    let approved = id_in_state(tx, document_id, "approved")?;
    let waiting = id_in_state(tx, document_id, "proposed")?;
    let etag = etag_of(document_id, approved.as_deref(), waiting.as_deref());
    if let Err(error) = if_match.check(&etag) {
        return Ok(Err(error));
    }
    let said = match fields(new) {
        Ok(said) => said,
        Err(error) => return Ok(Err(error)),
    };
    let base = waiting.as_deref().or(approved.as_deref());

    // Only an admin hands a document to somebody else: other writers do not
    // see the member list, and must not learn from here who is on it.
    let owner = new.owner_id.unwrap_or(&actor.user_id);
    let kept: Option<String> = match base {
        Some(id) => tx.query_row("SELECT owner_id FROM profiles WHERE id = ?1", [id], |row| {
            row.get(0)
        })?,
        None => None,
    };
    if owner != actor.user_id && kept.as_deref() != Some(owner) && role != Role::ProjectAdmin {
        deny(tx, &event, "owner_needs_admin")?;
        return Ok(Err(AuthError::Forbidden("owner_needs_admin").into()));
    }
    let known: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM users WHERE id = ?1)",
        [owner],
        |row| row.get(0),
    )?;
    if !known || !person(tx, project_id, owner)?.active {
        return Ok(Err(DocError::Invalid("owner_not_member")));
    }

    // Everything named is something the caller may see.
    let mut checked: Vec<(&str, String)> = Vec::new();
    for id in new
        .supersedes
        .into_iter()
        .chain(new.requires.iter().map(String::as_str))
    {
        if named(tx, actor, project_id, id)?.is_none() {
            return Ok(Err(DocError::Conflict("rule_target_not_found")));
        }
    }
    for id in new.checked {
        if id == document_id {
            return Ok(Err(DocError::Invalid("checked_itself")));
        }
        let head = match visible_document(tx, actor, project_id, id)? {
            Ok((source, _)) if source.state == "active" => source.head_revision_id,
            _ => None,
        };
        let Some(head) = head else {
            return Ok(Err(DocError::Conflict("checked_not_published")));
        };
        if !checked.iter().any(|(known, _)| known == id) {
            checked.push((id, head));
        }
    }
    let hidden_requires = unseen(tx, actor, project_id, base, "requires")?;
    let mut requires: Vec<&str> = new
        .requires
        .iter()
        .chain(&hidden_requires)
        .map(String::as_str)
        .collect();
    requires.sort_unstable();
    requires.dedup();
    let hidden_old = unseen(tx, actor, project_id, base, "supersedes")?;
    let supersedes = new.supersedes.or(hidden_old.first().map(String::as_str));

    if let Err(error) = settle(
        tx,
        project_id,
        &Wanted {
            code: &said.code,
            scope: &said.scope,
            document_id,
            from: new.effective_from,
            to: new.effective_to,
            supersedes,
            requires: &requires,
        },
        None,
    )? {
        return Ok(Err(error));
    }

    if let Some(waiting) = &waiting {
        close(tx, waiting, "cancelled", actor, None)?;
    }
    let id = new_id();
    tx.execute(
        &format!(
            "INSERT INTO profiles (id, document_id, kind, code, scope, owner_id, source, tests,
                                   effective_from, effective_to, state, proposed_by, proposed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'proposed', ?11, {NOW})"
        ),
        params![
            id,
            document_id,
            new.kind.as_str(),
            said.code,
            said.scope,
            owner,
            said.source,
            said.tests,
            new.effective_from,
            new.effective_to,
            actor.user_id
        ],
    )?;
    let mut link = tx.prepare_cached(
        "INSERT INTO profile_links (profile_id, relation, document_id, revision_id)
         VALUES (?1, ?2, ?3, ?4)",
    )?;
    if let Some(old) = supersedes {
        link.execute(params![id, "supersedes", old, None::<&str>])?;
    }
    for exception in &requires {
        link.execute(params![id, "requires", exception, None::<&str>])?;
    }
    for (source, revision) in &checked {
        link.execute(params![id, "checked", source, revision])?;
    }
    drop(link);
    audit::record(tx, &event, Outcome::Ok)?;
    report(tx, actor, project_id, document_id)
}

fn close(
    tx: &Transaction<'_>,
    profile_id: &str,
    state: &str,
    by: &Principal,
    reason: Option<&str>,
) -> rusqlite::Result<()> {
    tx.execute(
        &format!(
            "UPDATE profiles SET state = ?2, reason = ?4,
                    decided_by = coalesce(decided_by, ?3), decided_at = coalesce(decided_at, {NOW})
             WHERE id = ?1"
        ),
        params![profile_id, state, by.user_id, reason],
    )?;
    Ok(())
}

/// Approves, rejects or takes back the proposal the caller saw (`if_match`).
/// Approval checks everything again and writes the rule version search uses;
/// from the next request on, the document is in effect for its interval only.
pub fn decide(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    document_id: &str,
    if_match: &IfMatch,
    decision: Decision<'_>,
    request_id: Option<&str>,
) -> DocResult<Report> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: match decision {
            Decision::Approve => "profile.approve",
            Decision::Reject { .. } => "profile.reject",
            Decision::Cancel => "profile.cancel",
        },
        project_id: Some(project_id),
        object_id: Some(document_id),
        ..Event::default()
    };
    let action = match decision {
        Decision::Cancel => Action::WriteDocument {
            document_id: Some(document_id),
        },
        Decision::Approve | Decision::Reject { .. } => Action::ApproveRule { document_id },
    };
    if let Err(error) = allow_write(tx, actor, project_id, action, &event)? {
        return Ok(Err(error));
    }
    let Some(doc) = load_document(tx, project_id, document_id)? else {
        return Ok(Err(AuthError::NotFound.into()));
    };
    if doc.state != "active" {
        return Ok(Err(DocError::Conflict("document_withdrawn")));
    }
    let approved = id_in_state(tx, document_id, "approved")?;
    let waiting = id_in_state(tx, document_id, "proposed")?;
    let etag = etag_of(document_id, approved.as_deref(), waiting.as_deref());
    if let Err(error) = if_match.check(&etag) {
        return Ok(Err(error));
    }
    let Some(waiting) = waiting else {
        return Ok(Err(DocError::Conflict("no_proposal")));
    };
    match decision {
        Decision::Cancel => close(tx, &waiting, "cancelled", actor, None)?,
        Decision::Reject { reason } => {
            let reason = reason.trim();
            if reason.is_empty()
                || reason.chars().count() > MAX_REASON_CHARS
                || reason.chars().any(char::is_control)
            {
                return Ok(Err(DocError::Invalid("reason_required")));
            }
            close(tx, &waiting, "rejected", actor, Some(reason))?;
        }
        Decision::Approve => {
            if let Err(error) = approve(tx, actor, project_id, document_id, &waiting)? {
                return Ok(Err(error));
            }
            if let Some(before) = &approved {
                close(tx, before, "replaced", actor, None)?;
            }
            close(tx, &waiting, "approved", actor, None)?;
        }
    }
    audit::record(tx, &event, Outcome::Ok)?;
    report(tx, actor, project_id, document_id)
}

fn approve(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    document_id: &str,
    profile_id: &str,
) -> DocResult<()> {
    let found = view(tx, actor, project_id, profile_id)?;
    if !found.owner.active {
        return Ok(Err(DocError::Conflict("owner_not_member")));
    }
    let (mut supersedes, mut requires) = (None, Vec::new());
    for link in links(tx, profile_id)? {
        match (link.relation.as_str(), &link.revision_id) {
            ("supersedes", _) => supersedes = Some(link.document_id),
            ("requires", _) => requires.push(link.document_id),
            (_, Some(revision)) if !is_current(tx, project_id, &link.document_id, revision)? => {
                return Ok(Err(DocError::Conflict("checked_source_changed")));
            }
            _ => {}
        }
    }
    let requires: Vec<&str> = requires.iter().map(String::as_str).collect();
    if let Err(error) = settle(
        tx,
        project_id,
        &Wanted {
            code: &found.code,
            scope: &found.scope,
            document_id,
            from: &found.effective_from,
            to: found.effective_to.as_deref(),
            supersedes: supersedes.as_deref(),
            requires: &requires,
        },
        Some(actor),
    )? {
        return Ok(Err(error));
    }
    tx.execute(
        "UPDATE documents SET kind = ?2 WHERE id = ?1",
        [document_id, &found.kind],
    )?;
    Ok(Ok(()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_short_plain_names() {
        for good in ["PAY-RET-01", "ADR-0013", "BUG_12", "v1.2", "ab"] {
            assert!(valid_code(good), "{good}");
        }
        let long = "A".repeat(MAX_CODE_CHARS + 1);
        for bad in ["", "A", "-PAY", "PAY-", "PAY RET", "MÃ-01", "a/b", &long] {
            assert!(!valid_code(bad), "{bad}");
        }
    }

    #[test]
    fn texts_are_composed_and_hold_no_control_characters() {
        assert_eq!(
            text(" Đo\u{302}\u{301}i soát\r\n#12 ").as_deref(),
            Some("Đối soát\n#12")
        );
        assert_eq!(text("a\u{7}b"), None);
        assert_eq!(text(&"x".repeat(MAX_TEXT_CHARS + 1)), None);
    }
}
