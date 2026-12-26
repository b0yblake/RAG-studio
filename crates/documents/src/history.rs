//! What a document said before (L12-T02): its published revisions with who
//! wrote and who published each, and a draft made from an earlier one.
//!
//! History is for people who may write the document; readers have the
//! published head only. Bringing an earlier text back never moves the head
//! by itself: it makes a draft on the current head, which a person compares
//! and publishes as the next revision. Access, sharing and the profile are
//! those of today; nothing of them is taken from the old revision.

use rag_auth::Principal;
use rag_auth::audit::{self, Event, Outcome};
use rag_auth::policy::Action;
use rag_store::rusqlite::{self, Connection, OptionalExtension, Transaction, params};

use crate::service::{
    DraftView, Origin, allow_read, allow_write, insert_draft, load_document, must_draft, my_draft,
    visible_document,
};
use crate::{DocError, DocResult, NOW};

/// Newest revisions listed at once.
pub const MAX_LISTED: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionRow {
    pub revision_id: String,
    /// Counts from 1 in the order of publication.
    pub number: i64,
    /// `published`, `superseded` or `withdrawn`.
    pub state: String,
    pub author_name: String,
    /// Who asked for the publication, when a job recorded it.
    pub publisher_name: Option<String>,
    pub published_at: Option<String>,
    pub size: i64,
    pub origin: Origin,
    pub restored_from: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct History {
    pub document_id: String,
    pub path: String,
    pub state: String,
    pub etag: String,
    pub head_revision_id: Option<String>,
    /// Newest first, at most [`MAX_LISTED`].
    pub revisions: Vec<RevisionRow>,
    pub total: i64,
}

/// The published revisions of a document. No text: each one is opened on
/// its own, with access decided again. Of a withdrawn document only
/// project admins see the list, and nobody the text.
pub fn list_revisions(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    document_id: &str,
) -> DocResult<History> {
    let (doc, _) = match visible_document(conn, actor, project_id, document_id)? {
        Ok(found) => found,
        Err(error) => return Ok(Err(error)),
    };
    let write = Action::WriteDocument {
        document_id: Some(document_id),
    };
    if let Err(error) = allow_read(conn, actor, project_id, write)? {
        return Ok(Err(error));
    }
    let mut stmt = conn.prepare_cached(
        "SELECT r.id, row_number() OVER (ORDER BY r.created_at, r.rowid) AS number, r.state,
                a.display_name,
                (SELECT u.display_name FROM jobs j JOIN users u ON u.id = j.actor_id
                 WHERE j.result_revision_id = r.id LIMIT 1),
                r.published_at, b.size, r.source, r.git_commit, r.git_modified, r.restored_from
         FROM revisions r
         JOIN users a ON a.id = r.author_id
         JOIN blobs b ON b.hash = r.blob_hash
         WHERE r.document_id = ?1
         ORDER BY number DESC LIMIT ?2",
    )?;
    let revisions = stmt
        .query_map(params![document_id, MAX_LISTED as i64], |row| {
            Ok(RevisionRow {
                revision_id: row.get(0)?,
                number: row.get(1)?,
                state: row.get(2)?,
                author_name: row.get(3)?,
                publisher_name: row.get(4)?,
                published_at: row.get(5)?,
                size: row.get(6)?,
                origin: Origin::from_row(row, 7)?,
                restored_from: row.get(10)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let total = conn.query_row(
        "SELECT count(*) FROM revisions WHERE document_id = ?1",
        [document_id],
        |row| row.get(0),
    )?;
    Ok(Ok(History {
        document_id: doc.id,
        path: doc.path,
        state: doc.state,
        etag: doc.etag,
        head_revision_id: doc.head_revision_id,
        revisions,
        total,
    }))
}

/// Starts a draft with the text of an earlier revision, on the current
/// head. A person who already has an unfinished draft of the document must
/// name it by its ETag in `discard`: it is closed in the same step, so a
/// text is never set aside without being mentioned (409 `draft_exists`).
pub fn restore_draft(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    document_id: &str,
    revision_id: &str,
    discard: Option<&str>,
    request_id: Option<&str>,
) -> DocResult<DraftView> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "draft.restore",
        project_id: Some(project_id),
        object_id: Some(document_id),
        ..Event::default()
    };
    let write = Action::WriteDocument {
        document_id: Some(document_id),
    };
    if let Err(error) = allow_write(tx, actor, project_id, write, &event)? {
        return Ok(Err(error));
    }
    let Some(doc) = load_document(tx, project_id, document_id)? else {
        return Ok(Err(rag_auth::AuthError::NotFound.into()));
    };
    if doc.state != "active" {
        return Ok(Err(DocError::Conflict("document_withdrawn")));
    }
    let blob_hash: Option<String> = tx
        .query_row(
            "SELECT blob_hash FROM revisions WHERE id = ?1 AND document_id = ?2",
            params![revision_id, document_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(blob_hash) = blob_hash else {
        return Ok(Err(rag_auth::AuthError::NotFound.into()));
    };
    if doc.head_revision_id.as_deref() == Some(revision_id) {
        return Ok(Err(DocError::Conflict("already_head")));
    }
    if let Some(mine) = my_draft(tx, &actor.user_id, document_id)? {
        if mine.draft.state != "open" {
            return Ok(Err(DocError::Conflict("publish_in_progress")));
        }
        if discard != Some(mine.draft.etag.as_str()) {
            return Ok(Err(DocError::Conflict("draft_exists")));
        }
        tx.execute(
            &format!("UPDATE drafts SET state = 'discarded', updated_at = {NOW} WHERE id = ?1"),
            [&mine.draft.id],
        )?;
    }
    let draft_id = insert_draft(
        tx,
        document_id,
        doc.head_revision_id.as_deref(),
        &actor.user_id,
        &blob_hash,
        &Origin::web(),
    )?;
    tx.execute(
        "UPDATE drafts SET restored_from = ?2 WHERE id = ?1",
        params![draft_id, revision_id],
    )?;
    audit::record(tx, &event, Outcome::Ok)?;
    Ok(Ok(must_draft(tx, &draft_id)?))
}
