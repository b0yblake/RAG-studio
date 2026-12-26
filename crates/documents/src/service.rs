//! Document and draft operations (PLAN 4.2): create a document with its
//! first draft, branch a draft from the published head, save a draft with
//! `If-Match`, open a draft, open the published document and download its
//! exact source.
//!
//! Every call decides access again from the store (`rag_auth::policy`).
//! A document that has never been published, or has been withdrawn, does
//! not exist for readers: drafts reach nobody but their author, people with
//! a write grant on the document, and project admins.

use rag_auth::audit::{self, Event, Outcome};
use rag_auth::policy::{self, Action, Decision, Role};
use rag_auth::projects::decision_error;
use rag_auth::{AuthError, Principal};
use rag_store::rusqlite::{self, Connection, OptionalExtension, Transaction, params};

use crate::content::{Accept, MediaType, check_content, normalize_path};
use crate::{DocError, DocResult, IfMatch, NOW, new_etag, new_id};

/// The version of a repository a text was sent from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitMark {
    pub commit: String,
    /// Whether the file differed from that commit; `None` when unknown.
    pub modified: Option<bool>,
}

/// Where a text came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    /// `web`, `sync` (a folder, L11) or `rollback`.
    pub source: String,
    pub git: Option<GitMark>,
}

impl Origin {
    pub fn web() -> Self {
        Self {
            source: "web".into(),
            git: None,
        }
    }

    /// Reads `source, git_commit, git_modified` starting at `index`.
    pub(crate) fn from_row(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<Self> {
        let commit: Option<String> = row.get(index + 1)?;
        let modified: Option<bool> = row.get(index + 2)?;
        Ok(Self {
            source: row.get(index)?,
            git: commit.map(|commit| GitMark { commit, modified }),
        })
    }

    /// The values of `git_commit` and `git_modified`.
    pub(crate) fn git_columns(&self) -> (Option<&str>, Option<bool>) {
        match &self.git {
            Some(mark) => (Some(&mark.commit), mark.modified),
            None => (None, None),
        }
    }
}

/// The published revision a document currently serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadView {
    pub revision_id: String,
    pub author_id: String,
    pub sha256: String,
    pub size: i64,
    pub published_at: Option<String>,
    pub origin: Origin,
    /// The earlier revision whose text this one brought back (L12).
    pub restored_from: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentView {
    pub id: String,
    pub project_id: String,
    pub path: String,
    pub media_type: MediaType,
    pub restricted: bool,
    /// What the document is, when a person said so (`crate::profiles`).
    pub kind: Option<String>,
    /// `active` or `withdrawn`.
    pub state: String,
    /// Changes whenever the head changes (publish, rollback, withdraw).
    pub etag: String,
    pub head: Option<HeadView>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftView {
    pub id: String,
    pub document_id: String,
    pub base_revision_id: Option<String>,
    pub author_id: String,
    pub sha256: String,
    pub size: i64,
    pub etag: String,
    /// `open`, `published` or `discarded`.
    pub state: String,
    pub created_at: String,
    pub updated_at: String,
    pub origin: Origin,
    /// The earlier revision whose text this is, unchanged (L12).
    pub restored_from: Option<String>,
}

/// A view together with the text it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened<T> {
    pub view: T,
    pub content: Option<String>,
}

/// The exact bytes of the published head, for download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub document_id: String,
    pub revision_id: String,
    pub file_name: String,
    pub media_type: MediaType,
    pub sha256: String,
    pub etag: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
pub struct NewDocument<'a> {
    pub path: &'a str,
    pub media_type: Option<&'a str>,
    pub content: &'a str,
    pub sha256: Option<&'a str>,
    pub restricted: bool,
}

// ------------------------------------------------------------ helpers ----

pub(crate) fn denial_reason(decision: Decision) -> &'static str {
    match decision {
        Decision::Unauthenticated => "inactive_account",
        Decision::NotFound => "not_visible",
        Decision::Forbidden | Decision::Allow { .. } => "role_required",
    }
}

/// Decides `action`; a denial is audited inside the write transaction.
pub(crate) fn allow_write(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    action: Action<'_>,
    event: &Event<'_>,
) -> rusqlite::Result<Result<Role, DocError>> {
    match policy::authorize(tx, actor, project_id, action)? {
        Decision::Allow { role } => Ok(Ok(role)),
        decision => {
            deny(tx, event, denial_reason(decision))?;
            Ok(Err(decision_error(decision).into()))
        }
    }
}

pub(crate) fn deny(
    tx: &Transaction<'_>,
    event: &Event<'_>,
    reason: &'static str,
) -> rusqlite::Result<()> {
    audit::record(
        tx,
        &Event {
            reason: Some(reason),
            ..event.clone()
        },
        Outcome::Denied,
    )
}

pub(crate) fn allow_read(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    action: Action<'_>,
) -> rusqlite::Result<Result<Role, DocError>> {
    Ok(match policy::authorize(conn, actor, project_id, action)? {
        Decision::Allow { role } => Ok(role),
        decision => Err(decision_error(decision).into()),
    })
}

pub(crate) struct DocRow {
    pub(crate) id: String,
    pub(crate) project_id: String,
    pub(crate) path: String,
    pub(crate) media_type: String,
    pub(crate) restricted: bool,
    pub(crate) kind: Option<String>,
    pub(crate) state: String,
    pub(crate) etag: String,
    pub(crate) head_revision_id: Option<String>,
    pub(crate) created_at: String,
    pub(crate) updated_at: String,
}

pub(crate) fn load_document(
    conn: &Connection,
    project_id: &str,
    document_id: &str,
) -> rusqlite::Result<Option<DocRow>> {
    conn.query_row(
        "SELECT id, project_id, path, media_type, restricted, state, etag, head_revision_id,
                created_at, updated_at, kind
         FROM documents WHERE id = ?1 AND project_id = ?2",
        params![document_id, project_id],
        |row| {
            Ok(DocRow {
                id: row.get(0)?,
                project_id: row.get(1)?,
                path: row.get(2)?,
                media_type: row.get(3)?,
                restricted: row.get::<_, i64>(4)? == 1,
                state: row.get(5)?,
                etag: row.get(6)?,
                head_revision_id: row.get(7)?,
                created_at: row.get(8)?,
                updated_at: row.get(9)?,
                kind: row.get(10)?,
            })
        },
    )
    .optional()
}

pub(crate) fn head_view(conn: &Connection, revision_id: &str) -> rusqlite::Result<HeadView> {
    conn.query_row(
        "SELECT r.id, r.author_id, r.blob_hash, b.size, r.published_at,
                r.source, r.git_commit, r.git_modified, r.restored_from
         FROM revisions r JOIN blobs b ON b.hash = r.blob_hash WHERE r.id = ?1",
        [revision_id],
        |row| {
            Ok(HeadView {
                revision_id: row.get(0)?,
                author_id: row.get(1)?,
                sha256: row.get(2)?,
                size: row.get(3)?,
                published_at: row.get(4)?,
                origin: Origin::from_row(row, 5)?,
                restored_from: row.get(8)?,
            })
        },
    )
}

pub(crate) fn document_view(conn: &Connection, row: DocRow) -> rusqlite::Result<DocumentView> {
    let head = match &row.head_revision_id {
        Some(id) => Some(head_view(conn, id)?),
        None => None,
    };
    Ok(DocumentView {
        id: row.id,
        project_id: row.project_id,
        path: row.path,
        media_type: MediaType::parse(&row.media_type).unwrap_or(MediaType::Text),
        restricted: row.restricted,
        kind: row.kind,
        state: row.state,
        etag: row.etag,
        head,
        created_at: row.created_at,
        updated_at: row.updated_at,
    })
}

pub(crate) fn load_draft(conn: &Connection, draft_id: &str) -> rusqlite::Result<Option<DraftView>> {
    conn.query_row(
        "SELECT d.id, d.document_id, d.base_revision_id, d.author_id, d.blob_hash, b.size,
                d.etag, d.state, d.created_at, d.updated_at,
                d.source, d.git_commit, d.git_modified, d.restored_from
         FROM drafts d JOIN blobs b ON b.hash = d.blob_hash WHERE d.id = ?1",
        [draft_id],
        |row| {
            Ok(DraftView {
                id: row.get(0)?,
                document_id: row.get(1)?,
                base_revision_id: row.get(2)?,
                author_id: row.get(3)?,
                sha256: row.get(4)?,
                size: row.get(5)?,
                etag: row.get(6)?,
                state: row.get(7)?,
                created_at: row.get(8)?,
                updated_at: row.get(9)?,
                origin: Origin::from_row(row, 10)?,
                restored_from: row.get(13)?,
            })
        },
    )
    .optional()
}

pub(crate) fn blob_bytes(conn: &Connection, hash: &str) -> rusqlite::Result<Vec<u8>> {
    conn.query_row("SELECT content FROM blobs WHERE hash = ?1", [hash], |row| {
        row.get(0)
    })
}

pub(crate) fn blob_text(conn: &Connection, hash: &str) -> rusqlite::Result<String> {
    let bytes = blob_bytes(conn, hash)?;
    // Only text that passed `check_content` (a Rust `&str`) is stored.
    String::from_utf8(bytes).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Blob, Box::new(error))
    })
}

/// Stores content once per hash; blobs never change.
pub(crate) fn store_blob(tx: &Transaction<'_>, hash: &str, text: &str) -> rusqlite::Result<()> {
    tx.execute(
        &format!(
            "INSERT INTO blobs (hash, size, content, created_at) VALUES (?1, ?2, ?3, {NOW})
             ON CONFLICT(hash) DO NOTHING"
        ),
        params![hash, text.len() as i64, text.as_bytes()],
    )?;
    Ok(())
}

pub(crate) fn insert_draft(
    tx: &Transaction<'_>,
    document_id: &str,
    base_revision_id: Option<&str>,
    author_id: &str,
    blob_hash: &str,
    origin: &Origin,
) -> rusqlite::Result<String> {
    let id = new_id();
    let (commit, modified) = origin.git_columns();
    tx.execute(
        &format!(
            "INSERT INTO drafts (id, document_id, base_revision_id, author_id, blob_hash, etag,
                                 state, created_at, updated_at, source, git_commit, git_modified)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'open', {NOW}, {NOW}, ?7, ?8, ?9)"
        ),
        params![
            id,
            document_id,
            base_revision_id,
            author_id,
            blob_hash,
            new_etag()?,
            origin.source,
            commit,
            modified
        ],
    )?;
    Ok(id)
}

/// Replaces the text of an open draft that still has `etag`. A text taken
/// from an earlier revision stays marked as such only while it is that text.
pub(crate) fn update_draft(
    tx: &Transaction<'_>,
    draft: &DraftView,
    blob_hash: &str,
    origin: &Origin,
) -> rusqlite::Result<()> {
    let (commit, modified) = origin.git_columns();
    tx.execute(
        &format!(
            "UPDATE drafts SET blob_hash = ?2, etag = ?3, updated_at = {NOW},
                               source = ?5, git_commit = ?6, git_modified = ?7,
                               restored_from = CASE WHEN blob_hash = ?2 THEN restored_from END
             WHERE id = ?1 AND etag = ?4 AND state = 'open'"
        ),
        params![
            draft.id,
            blob_hash,
            new_etag()?,
            draft.etag,
            origin.source,
            commit,
            modified
        ],
    )?;
    Ok(())
}

pub(crate) fn must_draft(conn: &Connection, draft_id: &str) -> rusqlite::Result<DraftView> {
    load_draft(conn, draft_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

pub(crate) fn file_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_owned()
}

// ---------------------------------------------------------- operations ----

/// Creates a document with its first draft. Nothing is published: readers
/// do not see the document until a revision is published (L03-T04).
pub fn create_document(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    new: &NewDocument<'_>,
    request_id: Option<&str>,
) -> DocResult<(DocumentView, DraftView)> {
    let accept = Accept::Documents;
    create(
        tx,
        actor,
        project_id,
        new,
        accept,
        &Origin::web(),
        request_id,
    )
}

pub(crate) fn create(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    new: &NewDocument<'_>,
    accept: Accept,
    origin: &Origin,
    request_id: Option<&str>,
) -> DocResult<(DocumentView, DraftView)> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "document.create",
        project_id: Some(project_id),
        ..Event::default()
    };
    let role = match allow_write(
        tx,
        actor,
        project_id,
        Action::WriteDocument { document_id: None },
        &event,
    )? {
        Ok(role) => role,
        Err(error) => return Ok(Err(error)),
    };
    if new.restricted && role != Role::ProjectAdmin {
        deny(tx, &event, "restricted_needs_admin")?;
        return Ok(Err(AuthError::Forbidden("restricted_needs_admin").into()));
    }
    let (path, media) = match normalize_path(new.path, new.media_type, accept) {
        Ok(found) => found,
        Err(error) => return Ok(Err(error)),
    };
    let hash = match check_content(&path, new.content, new.sha256) {
        Ok(hash) => hash,
        Err(error) => return Ok(Err(error)),
    };
    let taken: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM documents WHERE project_id = ?1 AND path = ?2 COLLATE NOCASE)",
        params![project_id, path],
        |row| row.get::<_, i64>(0).map(|found| found == 1),
    )?;
    if taken {
        return Ok(Err(DocError::Conflict("path_exists")));
    }
    store_blob(tx, &hash, new.content)?;
    let document_id = new_id();
    tx.execute(
        &format!(
            "INSERT INTO documents (id, project_id, path, media_type, restricted, created_by,
                                    etag, state, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'active', {NOW}, {NOW})"
        ),
        params![
            document_id,
            project_id,
            path,
            media.as_str(),
            i64::from(new.restricted),
            actor.user_id,
            new_etag()?
        ],
    )?;
    let draft_id = insert_draft(tx, &document_id, None, &actor.user_id, &hash, origin)?;
    audit::record(
        tx,
        &Event {
            object_id: Some(&document_id),
            ..event
        },
        Outcome::Ok,
    )?;
    let row =
        load_document(tx, project_id, &document_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    Ok(Ok((document_view(tx, row)?, must_draft(tx, &draft_id)?)))
}

/// Starts a new draft of an existing document from its published head
/// (or from `content` when given). Several people may hold drafts of the
/// same head; publishing decides which becomes the next head (L03-T02).
pub fn create_draft(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    document_id: &str,
    content: Option<&str>,
    sha256: Option<&str>,
    request_id: Option<&str>,
) -> DocResult<DraftView> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "draft.create",
        project_id: Some(project_id),
        object_id: Some(document_id),
        ..Event::default()
    };
    if let Err(error) = allow_write(
        tx,
        actor,
        project_id,
        Action::WriteDocument {
            document_id: Some(document_id),
        },
        &event,
    )? {
        return Ok(Err(error));
    }
    let Some(doc) = load_document(tx, project_id, document_id)? else {
        return Ok(Err(AuthError::NotFound.into()));
    };
    if doc.state != "active" {
        return Ok(Err(DocError::Conflict("document_withdrawn")));
    }
    let base = doc.head_revision_id.clone();
    let hash = match (content, &base) {
        (Some(text), _) => match check_content(&doc.path, text, sha256) {
            Ok(hash) => {
                store_blob(tx, &hash, text)?;
                hash
            }
            Err(error) => return Ok(Err(error)),
        },
        (None, Some(revision_id)) => head_view(tx, revision_id)?.sha256,
        (None, None) => return Ok(Err(DocError::Invalid("content_required"))),
    };
    let draft_id = insert_draft(
        tx,
        document_id,
        base.as_deref(),
        &actor.user_id,
        &hash,
        &Origin::web(),
    )?;
    audit::record(tx, &event, Outcome::Ok)?;
    Ok(Ok(must_draft(tx, &draft_id)?))
}

/// Saves new content into an open draft. `if_match` must name the draft's
/// current ETag: a missing header is refused (428), a stale one too (412),
/// so two tabs cannot silently overwrite each other.
#[allow(clippy::too_many_arguments)]
pub fn save_draft(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    draft_id: &str,
    if_match: &IfMatch,
    content: &str,
    sha256: Option<&str>,
    request_id: Option<&str>,
) -> DocResult<DraftView> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "draft.save",
        project_id: Some(project_id),
        object_id: Some(draft_id),
        ..Event::default()
    };
    if let Err(error) = allow_write(
        tx,
        actor,
        project_id,
        Action::ReadDraft { draft_id },
        &event,
    )? {
        return Ok(Err(error));
    }
    let draft = must_draft(tx, draft_id)?;
    if let Err(error) = allow_write(
        tx,
        actor,
        project_id,
        Action::WriteDocument {
            document_id: Some(&draft.document_id),
        },
        &event,
    )? {
        return Ok(Err(error));
    }
    let Some(doc) = load_document(tx, project_id, &draft.document_id)? else {
        return Ok(Err(AuthError::NotFound.into()));
    };
    if doc.state != "active" {
        return Ok(Err(DocError::Conflict("document_withdrawn")));
    }
    match draft.state.as_str() {
        "open" => {}
        // What a pending job publishes was fixed when it was accepted.
        "publishing" => return Ok(Err(DocError::Conflict("publish_in_progress"))),
        _ => return Ok(Err(DocError::Conflict("draft_closed"))),
    }
    if let Err(error) = if_match.check(&draft.etag) {
        return Ok(Err(error));
    }
    let hash = match check_content(&doc.path, content, sha256) {
        Ok(hash) => hash,
        Err(error) => return Ok(Err(error)),
    };
    store_blob(tx, &hash, content)?;
    update_draft(tx, &draft, &hash, &Origin::web())?;
    audit::record(tx, &event, Outcome::Ok)?;
    Ok(Ok(must_draft(tx, draft_id)?))
}

/// Opens a draft with its text. Readers, other editors without a write
/// grant and people outside the project get "not found".
pub fn get_draft(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    draft_id: &str,
) -> DocResult<Opened<DraftView>> {
    if let Err(error) = allow_read(conn, actor, project_id, Action::ReadDraft { draft_id })? {
        return Ok(Err(error));
    }
    let draft = must_draft(conn, draft_id)?;
    let content = blob_text(conn, &draft.sha256)?;
    Ok(Ok(Opened {
        view: draft,
        content: Some(content),
    }))
}

/// Visibility of a document beyond the membership check: a document with
/// no published head is visible only to people who may write it; a
/// withdrawn one only to project admins (metadata, no text).
pub(crate) fn visible_document(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    document_id: &str,
) -> DocResult<(DocRow, Role)> {
    let role = match allow_read(
        conn,
        actor,
        project_id,
        Action::ReadDocument { document_id },
    )? {
        Ok(role) => role,
        Err(error) => return Ok(Err(error)),
    };
    let Some(doc) = load_document(conn, project_id, document_id)? else {
        return Ok(Err(AuthError::NotFound.into()));
    };
    if doc.state != "active" && role != Role::ProjectAdmin {
        return Ok(Err(AuthError::NotFound.into()));
    }
    if doc.head_revision_id.is_none() {
        let writer = policy::authorize(
            conn,
            actor,
            project_id,
            Action::WriteDocument {
                document_id: Some(document_id),
            },
        )?
        .is_allowed();
        if !writer {
            return Ok(Err(AuthError::NotFound.into()));
        }
    }
    Ok(Ok((doc, role)))
}

/// Opens a document: metadata, ETag and the text of the published head.
/// A withdrawn document shows no text, even to admins.
pub fn get_document(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    document_id: &str,
) -> DocResult<Opened<DocumentView>> {
    let (doc, _) = match visible_document(conn, actor, project_id, document_id)? {
        Ok(found) => found,
        Err(error) => return Ok(Err(error)),
    };
    let view = document_view(conn, doc)?;
    let content = match (&view.head, view.state.as_str()) {
        (Some(head), "active") => Some(blob_text(conn, &head.sha256)?),
        _ => None,
    };
    Ok(Ok(Opened { view, content }))
}

/// The caller's own unfinished draft of a document and the last job they
/// asked for on it (shown as draft / indexing / conflict / failed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MyDraft {
    pub draft: DraftView,
    pub job: Option<crate::publish::JobView>,
}

/// One row of the library, as the caller may see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedDocument {
    pub view: DocumentView,
    /// Display name of the head's author.
    pub head_author_name: Option<String>,
    /// Whether the caller may start or save a draft of it.
    pub can_write: bool,
    /// Whether the caller may withdraw it (project admins).
    pub can_withdraw: bool,
    pub my_draft: Option<MyDraft>,
}

/// The library of one project for one caller (L04-T01).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Library {
    pub role: Role,
    /// Whether the caller may create documents in the project.
    pub can_create: bool,
    pub documents: Vec<ListedDocument>,
}

/// Lists the documents of a project the caller may see, by path. Each row
/// goes through the same decision as opening it ([`get_document`]), so the
/// list never names a document that opening would hide: drafts that were
/// never published only for people who may write them, restricted
/// documents only for admins and grantees, withdrawn ones only for admins.
/// Access is decided again on every call; a caller who lost the project
/// gets "not found", like any other route.
pub fn list_documents(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
) -> DocResult<Library> {
    let role = match allow_read(conn, actor, project_id, Action::ViewProject)? {
        Ok(role) => role,
        Err(error) => return Ok(Err(error)),
    };
    let can_create = policy::authorize(
        conn,
        actor,
        project_id,
        Action::WriteDocument { document_id: None },
    )?
    .is_allowed();
    let ids: Vec<String> = {
        let mut stmt = conn.prepare_cached(
            "SELECT id FROM documents WHERE project_id = ?1
             ORDER BY path COLLATE NOCASE, id",
        )?;
        let rows = stmt.query_map([project_id], |row| row.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let mut documents = Vec::new();
    for id in ids {
        // A row the caller may not open is left out without a trace.
        let Ok((doc, _)) = visible_document(conn, actor, project_id, &id)? else {
            continue;
        };
        let decide = |action| -> rusqlite::Result<bool> {
            Ok(policy::authorize(conn, actor, project_id, action)?.is_allowed())
        };
        let active = doc.state == "active";
        let can_write = active
            && decide(Action::WriteDocument {
                document_id: Some(&id),
            })?;
        let can_withdraw = active && decide(Action::WithdrawDocument { document_id: &id })?;
        let view = document_view(conn, doc)?;
        let head_author_name = match &view.head {
            Some(head) => conn
                .query_row(
                    "SELECT display_name FROM users WHERE id = ?1",
                    [&head.author_id],
                    |row| row.get(0),
                )
                .optional()?,
            None => None,
        };
        let my_draft = if can_write {
            my_draft(conn, &actor.user_id, &id)?
        } else {
            None
        };
        documents.push(ListedDocument {
            view,
            head_author_name,
            can_write,
            can_withdraw,
            my_draft,
        });
    }
    Ok(Ok(Library {
        role,
        can_create,
        documents,
    }))
}

/// The caller's newest open or publishing draft of the document, with the
/// last job the caller requested on it.
pub(crate) fn my_draft(
    conn: &Connection,
    user_id: &str,
    document_id: &str,
) -> rusqlite::Result<Option<MyDraft>> {
    let draft_id: Option<String> = conn
        .query_row(
            "SELECT id FROM drafts
             WHERE document_id = ?1 AND author_id = ?2 AND state IN ('open', 'publishing')
             ORDER BY updated_at DESC, id DESC LIMIT 1",
            params![document_id, user_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(draft_id) = draft_id else {
        return Ok(None);
    };
    let draft = must_draft(conn, &draft_id)?;
    let job_id: Option<String> = conn
        .query_row(
            "SELECT id FROM jobs WHERE draft_id = ?1 AND actor_id = ?2
             ORDER BY created_at DESC, id DESC LIMIT 1",
            params![draft_id, user_id],
            |row| row.get(0),
        )
        .optional()?;
    let job = match job_id {
        Some(id) => crate::publish::load_job(conn, &id)?,
        None => None,
    };
    Ok(Some(MyDraft { draft, job }))
}

/// The exact bytes of the published head of an active document.
pub fn get_source(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    document_id: &str,
) -> DocResult<Source> {
    let (doc, _) = match visible_document(conn, actor, project_id, document_id)? {
        Ok(found) => found,
        Err(error) => return Ok(Err(error)),
    };
    let (Some(revision_id), "active") = (doc.head_revision_id.as_deref(), doc.state.as_str())
    else {
        return Ok(Err(AuthError::NotFound.into()));
    };
    let head = head_view(conn, revision_id)?;
    Ok(Ok(Source {
        document_id: doc.id,
        revision_id: head.revision_id,
        file_name: file_name(&doc.path),
        media_type: MediaType::parse(&doc.media_type).unwrap_or(MediaType::Text),
        bytes: blob_bytes(conn, &head.sha256)?,
        sha256: head.sha256,
        etag: doc.etag,
    }))
}

/// The exact bytes of one published revision, as cited by a search hit.
/// Access is decided again on every open. The current head is open to
/// every reader of the document; an older revision is history, open to
/// those who may write the document, while readers get
/// `revision_superseded` and search again. Nothing of a withdrawn
/// document is served here.
pub fn get_revision_source(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    document_id: &str,
    revision_id: &str,
) -> DocResult<Source> {
    let (doc, _) = match visible_document(conn, actor, project_id, document_id)? {
        Ok(found) => found,
        Err(error) => return Ok(Err(error)),
    };
    if doc.state != "active" || doc.head_revision_id.is_none() {
        return Ok(Err(AuthError::NotFound.into()));
    }
    let state: Option<String> = conn
        .query_row(
            "SELECT state FROM revisions WHERE id = ?1 AND document_id = ?2",
            [revision_id, document_id],
            |row| row.get(0),
        )
        .optional()?;
    match state.as_deref() {
        Some("published") if doc.head_revision_id.as_deref() == Some(revision_id) => {}
        Some("superseded") => {
            let writer = policy::authorize(
                conn,
                actor,
                project_id,
                Action::WriteDocument {
                    document_id: Some(document_id),
                },
            )?
            .is_allowed();
            if !writer {
                return Ok(Err(DocError::Conflict("revision_superseded")));
            }
        }
        _ => return Ok(Err(AuthError::NotFound.into())),
    }
    let revision = head_view(conn, revision_id)?;
    Ok(Ok(Source {
        document_id: doc.id,
        revision_id: revision.revision_id,
        file_name: file_name(&doc.path),
        media_type: MediaType::parse(&doc.media_type).unwrap_or(MediaType::Text),
        bytes: blob_bytes(conn, &revision.sha256)?,
        sha256: revision.sha256,
        etag: doc.etag,
    }))
}
