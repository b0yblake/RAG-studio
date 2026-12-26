//! Publishing requests, rollback, withdrawal and their jobs (L03-T02,
//! L03-T04, PLAN 4.2).
//!
//! A request only records a job and its outbox row; the worker
//! ([`crate::worker`]) indexes and then activates a new snapshot in one
//! transaction. What a job publishes (content hash, base revision, the
//! document ETag the request named) is captured when it is accepted, so a
//! later edit of the draft cannot change it.
//!
//! Lost updates: the request names the document's current ETag
//! (`If-Match`, 428/412) and the draft's base revision; the worker checks
//! both again before activating. Of two drafts of one base, only the first
//! published becomes the head; the other gets `base_changed` and must be
//! redone on the new head (nothing is merged automatically).
//!
//! Retries: an `Idempotency-Key` is bound to the actor, the project, the
//! operation and the request's payload. Only hashes are stored. The same
//! key with the same payload returns the same job, after access is decided
//! again; with another payload it is refused (409).

use rag_auth::Principal;
use rag_auth::audit::{self, Event, Outcome};
use rag_auth::policy::{Action, Role};
use rag_store::rusqlite::{self, Connection, OptionalExtension, Transaction, params};

use crate::service::{
    DocumentView, allow_read, allow_write, document_view, load_document, load_draft,
};
use crate::{DocError, DocResult, IfMatch, NOW, new_etag, new_id, sha256_hex};

/// Accepted `Idempotency-Key` length (visible ASCII only).
pub const KEY_CHARS: std::ops::RangeInclusive<usize> = 8..=128;
/// Longest withdrawal reason kept in the audit and the document.
pub const MAX_REASON_CHARS: usize = 500;

/// Job states (PLAN 4.2). The first three are pending.
pub const PENDING: [&str; 3] = ["queued", "indexing", "validating"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobView {
    pub id: String,
    pub project_id: String,
    /// `publish`, `rollback`, `withdraw` or `sync`.
    pub kind: String,
    /// queued, indexing, validating, published, conflict, failed, cancelled.
    pub state: String,
    pub document_id: Option<String>,
    pub draft_id: Option<String>,
    pub base_revision_id: Option<String>,
    /// The revision this job published, once `published`.
    pub revision_id: Option<String>,
    /// The snapshot this job activated, once `published`.
    pub snapshot_id: Option<String>,
    pub error_code: Option<String>,
    pub attempt: i64,
    pub created_at: String,
    pub updated_at: String,
}

/// A request accepted for processing (HTTP 202). `replayed` is true when an
/// earlier request with the same key and payload already created the job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepted {
    pub job: JobView,
    pub replayed: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct PublishRequest<'a> {
    pub document_id: &'a str,
    pub draft_id: &'a str,
    /// The revision the draft was started from; `None` for a document that
    /// has never been published.
    pub base_revision_id: Option<&'a str>,
    pub if_match: &'a IfMatch,
    pub idempotency_key: Option<&'a str>,
}

pub(crate) fn load_job(conn: &Connection, job_id: &str) -> rusqlite::Result<Option<JobView>> {
    conn.query_row(
        "SELECT id, project_id, kind, state, document_id, draft_id, base_revision_id,
                result_revision_id, result_snapshot_id, error_code, attempt, created_at, updated_at
         FROM jobs WHERE id = ?1",
        [job_id],
        |row| {
            Ok(JobView {
                id: row.get(0)?,
                project_id: row.get(1)?,
                kind: row.get(2)?,
                state: row.get(3)?,
                document_id: row.get(4)?,
                draft_id: row.get(5)?,
                base_revision_id: row.get(6)?,
                revision_id: row.get(7)?,
                snapshot_id: row.get(8)?,
                error_code: row.get(9)?,
                attempt: row.get(10)?,
                created_at: row.get(11)?,
                updated_at: row.get(12)?,
            })
        },
    )
    .optional()
}

pub(crate) fn must_job(conn: &Connection, job_id: &str) -> rusqlite::Result<JobView> {
    load_job(conn, job_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

/// Hash of a client key; the key itself is never stored or logged.
pub(crate) fn key_hash(key: Option<&str>) -> Result<String, DocError> {
    let Some(key) = key else {
        return Err(DocError::Invalid("idempotency_key_required"));
    };
    if !KEY_CHARS.contains(&key.len()) || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(DocError::Invalid("invalid_idempotency_key"));
    }
    Ok(sha256_hex(format!("rag-idempotency\n{key}").as_bytes()))
}

pub(crate) fn payload_hash(parts: &[&str]) -> String {
    sha256_hex(parts.join("\n").as_bytes())
}

/// The `If-Match` tags as part of a payload (order-independent).
fn if_match_part(if_match: &IfMatch) -> String {
    match if_match {
        IfMatch::Missing => String::new(),
        IfMatch::Any => "*".into(),
        IfMatch::Tags(tags) => {
            let mut tags = tags.clone();
            tags.sort();
            tags.join(",")
        }
    }
}

/// The job an earlier request with this key created, if any. `Err` when
/// the key was used for a different payload.
pub(crate) fn replay(
    tx: &Transaction<'_>,
    project_id: &str,
    actor: &Principal,
    key_hash: &str,
    payload: &str,
) -> rusqlite::Result<Option<Result<JobView, DocError>>> {
    let found: Option<(String, String)> = tx
        .query_row(
            "SELECT id, payload_hash FROM jobs
             WHERE project_id = ?1 AND actor_id = ?2 AND idempotency_key_hash = ?3",
            params![project_id, actor.user_id, key_hash],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(match found {
        None => None,
        Some((id, stored)) if stored == payload => Some(Ok(must_job(tx, &id)?)),
        Some(_) => Some(Err(DocError::Conflict("idempotency_key_reused"))),
    })
}

/// A pending job on the document, if any.
pub(crate) fn pending_job(
    conn: &Connection,
    document_id: &str,
) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT id FROM jobs WHERE document_id = ?1
           AND state IN ('queued', 'indexing', 'validating')
         ORDER BY created_at LIMIT 1",
        [document_id],
        |row| row.get(0),
    )
    .optional()
}

pub(crate) struct NewJob<'a> {
    pub(crate) project_id: &'a str,
    pub(crate) kind: &'a str,
    pub(crate) actor_id: &'a str,
    pub(crate) key_hash: &'a str,
    pub(crate) payload_hash: &'a str,
    /// `None` for a sync of the whole project.
    pub(crate) document_id: Option<&'a str>,
    pub(crate) draft_id: Option<&'a str>,
    pub(crate) blob_hash: Option<&'a str>,
    pub(crate) base_revision_id: Option<&'a str>,
    pub(crate) source_revision_id: Option<&'a str>,
    pub(crate) head_etag: &'a str,
}

/// Records the job, its index run and its outbox row in the caller's
/// transaction.
pub(crate) fn enqueue(tx: &Transaction<'_>, job: &NewJob<'_>) -> rusqlite::Result<String> {
    let id = new_id();
    tx.execute(
        &format!(
            "INSERT INTO jobs (id, project_id, kind, actor_id, idempotency_key_hash, payload_hash,
                               state, document_id, draft_id, blob_hash, base_revision_id,
                               source_revision_id, head_etag, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'queued', ?7, ?8, ?9, ?10, ?11, ?12, {NOW}, {NOW})"
        ),
        params![
            id,
            job.project_id,
            job.kind,
            job.actor_id,
            job.key_hash,
            job.payload_hash,
            job.document_id,
            job.draft_id,
            job.blob_hash,
            job.base_revision_id,
            job.source_revision_id,
            job.head_etag,
        ],
    )?;
    rag_index::runs::start(tx, &id, job.project_id, job.kind, job.document_id)?;
    tx.execute(
        &format!(
            "INSERT INTO outbox (job_id, project_id, event_type, payload, created_at)
             VALUES (?1, ?2, ?3, json_object('job_id', ?1, 'document_id', ?4), {NOW})"
        ),
        params![
            id,
            job.project_id,
            format!("{}.requested", job.kind),
            job.document_id
        ],
    )?;
    Ok(id)
}

/// Accepts a request to publish a draft as the document's next head.
pub fn request_publish(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    req: &PublishRequest<'_>,
    request_id: Option<&str>,
) -> DocResult<Accepted> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "document.publish",
        project_id: Some(project_id),
        object_id: Some(req.document_id),
        ..Event::default()
    };
    if let Err(error) = allow_write(
        tx,
        actor,
        project_id,
        Action::WriteDocument {
            document_id: Some(req.document_id),
        },
        &event,
    )? {
        return Ok(Err(error));
    }
    let key = match key_hash(req.idempotency_key) {
        Ok(key) => key,
        Err(error) => return Ok(Err(error)),
    };
    let payload = payload_hash(&[
        "publish",
        req.document_id,
        req.draft_id,
        req.base_revision_id.unwrap_or(""),
        &if_match_part(req.if_match),
    ]);
    if let Some(found) = replay(tx, project_id, actor, &key, &payload)? {
        return Ok(found.map(|job| Accepted {
            job,
            replayed: true,
        }));
    }

    let Some(doc) = load_document(tx, project_id, req.document_id)? else {
        return Ok(Err(rag_auth::AuthError::NotFound.into()));
    };
    if doc.state != "active" {
        return Ok(Err(DocError::Conflict("document_withdrawn")));
    }
    // The draft must be one this person may open, of this document.
    if let Err(error) = allow_write(
        tx,
        actor,
        project_id,
        Action::ReadDraft {
            draft_id: req.draft_id,
        },
        &event,
    )? {
        return Ok(Err(error));
    }
    let Some(draft) = load_draft(tx, req.draft_id)?.filter(|d| d.document_id == doc.id) else {
        return Ok(Err(rag_auth::AuthError::NotFound.into()));
    };
    match draft.state.as_str() {
        "open" => {}
        "publishing" => return Ok(Err(DocError::Conflict("publish_in_progress"))),
        _ => return Ok(Err(DocError::Conflict("draft_closed"))),
    }
    if let Err(error) = req.if_match.check(&doc.etag) {
        return Ok(Err(error));
    }
    if draft.base_revision_id != doc.head_revision_id
        || req.base_revision_id != doc.head_revision_id.as_deref()
    {
        return Ok(Err(DocError::BaseChanged {
            head_revision_id: doc.head_revision_id,
            etag: doc.etag,
        }));
    }
    if let Some(code) = crate::profiles::needs_approval(tx, &doc.id)? {
        return Ok(Err(DocError::Conflict(code)));
    }
    if pending_job(tx, &doc.id)?.is_some() {
        return Ok(Err(DocError::Conflict("publish_in_progress")));
    }
    let job_id = enqueue(
        tx,
        &NewJob {
            project_id,
            kind: "publish",
            actor_id: &actor.user_id,
            key_hash: &key,
            payload_hash: &payload,
            document_id: Some(&doc.id),
            draft_id: Some(&draft.id),
            blob_hash: Some(&draft.sha256),
            base_revision_id: doc.head_revision_id.as_deref(),
            source_revision_id: None,
            head_etag: &doc.etag,
        },
    )?;
    tx.execute(
        &format!("UPDATE drafts SET state = 'publishing', updated_at = {NOW} WHERE id = ?1"),
        [&draft.id],
    )?;
    audit::record(tx, &event, Outcome::Ok)?;
    Ok(Ok(Accepted {
        job: must_job(tx, &job_id)?,
        replayed: false,
    }))
}

/// Accepts a request to make an earlier revision's content the head again.
/// The result is a new revision (history is never rewritten).
#[allow(clippy::too_many_arguments)]
pub fn request_rollback(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    document_id: &str,
    revision_id: &str,
    if_match: &IfMatch,
    idempotency_key: Option<&str>,
    request_id: Option<&str>,
) -> DocResult<Accepted> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "document.rollback",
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
    let key = match key_hash(idempotency_key) {
        Ok(key) => key,
        Err(error) => return Ok(Err(error)),
    };
    let payload = payload_hash(&[
        "rollback",
        document_id,
        revision_id,
        &if_match_part(if_match),
    ]);
    if let Some(found) = replay(tx, project_id, actor, &key, &payload)? {
        return Ok(found.map(|job| Accepted {
            job,
            replayed: true,
        }));
    }
    let Some(doc) = load_document(tx, project_id, document_id)? else {
        return Ok(Err(rag_auth::AuthError::NotFound.into()));
    };
    if doc.state != "active" {
        return Ok(Err(DocError::Conflict("document_withdrawn")));
    }
    let target: Option<String> = tx
        .query_row(
            "SELECT blob_hash FROM revisions WHERE id = ?1 AND document_id = ?2",
            params![revision_id, document_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(blob_hash) = target else {
        return Ok(Err(rag_auth::AuthError::NotFound.into()));
    };
    if let Err(error) = if_match.check(&doc.etag) {
        return Ok(Err(error));
    }
    if doc.head_revision_id.as_deref() == Some(revision_id) {
        return Ok(Err(DocError::Conflict("already_head")));
    }
    if let Some(code) = crate::profiles::needs_approval(tx, &doc.id)? {
        return Ok(Err(DocError::Conflict(code)));
    }
    if pending_job(tx, &doc.id)?.is_some() {
        return Ok(Err(DocError::Conflict("publish_in_progress")));
    }
    let job_id = enqueue(
        tx,
        &NewJob {
            project_id,
            kind: "rollback",
            actor_id: &actor.user_id,
            key_hash: &key,
            payload_hash: &payload,
            document_id: Some(&doc.id),
            draft_id: None,
            blob_hash: Some(&blob_hash),
            base_revision_id: doc.head_revision_id.as_deref(),
            source_revision_id: Some(revision_id),
            head_etag: &doc.etag,
        },
    )?;
    audit::record(tx, &event, Outcome::Ok)?;
    Ok(Ok(Accepted {
        job: must_job(tx, &job_id)?,
        replayed: false,
    }))
}

/// Withdraws a document now: from this transaction on no read, search or
/// source returns it, pending jobs on it are cancelled and its drafts
/// closed. A cleanup job then builds a snapshot without it. A withdrawn
/// document never comes back (no draft, publish or rollback).
pub fn withdraw(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    document_id: &str,
    if_match: &IfMatch,
    reason: &str,
    request_id: Option<&str>,
) -> DocResult<(DocumentView, Option<JobView>)> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "document.withdraw",
        project_id: Some(project_id),
        object_id: Some(document_id),
        ..Event::default()
    };
    if let Err(error) = allow_write(
        tx,
        actor,
        project_id,
        Action::WithdrawDocument { document_id },
        &event,
    )? {
        return Ok(Err(error));
    }
    let reason = reason.trim();
    if reason.is_empty()
        || reason.chars().count() > MAX_REASON_CHARS
        || reason.chars().any(char::is_control)
    {
        return Ok(Err(DocError::Invalid("reason_required")));
    }
    let Some(doc) = load_document(tx, project_id, document_id)? else {
        return Ok(Err(rag_auth::AuthError::NotFound.into()));
    };
    if doc.state != "active" {
        return Ok(Err(DocError::Conflict("document_withdrawn")));
    }
    if let Err(error) = if_match.check(&doc.etag) {
        return Ok(Err(error));
    }
    tx.execute(
        &format!(
            "UPDATE documents SET state = 'withdrawn', withdrawn_at = {NOW}, withdrawn_reason = ?2,
                                  etag = ?3, updated_at = {NOW}
             WHERE id = ?1"
        ),
        params![document_id, reason, new_etag()?],
    )?;
    if let Some(head) = &doc.head_revision_id {
        tx.execute(
            "UPDATE revisions SET state = 'withdrawn' WHERE id = ?1",
            [head],
        )?;
    }
    tx.execute(
        &format!(
            "UPDATE jobs SET state = 'cancelled', error_code = 'document_withdrawn', updated_at = {NOW}
             WHERE document_id = ?1 AND state IN ('queued', 'indexing', 'validating')"
        ),
        [document_id],
    )?;
    tx.execute(
        &format!(
            "UPDATE drafts SET state = 'discarded', updated_at = {NOW}
             WHERE document_id = ?1 AND state IN ('open', 'publishing')"
        ),
        [document_id],
    )?;
    tx.execute(
        &format!(
            "UPDATE outbox SET delivered_at = {NOW}
             WHERE delivered_at IS NULL AND job_id IN
                   (SELECT id FROM jobs WHERE document_id = ?1 AND state = 'cancelled')"
        ),
        [document_id],
    )?;
    let in_snapshot: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM snapshot_entries e
                        JOIN projects p ON p.active_snapshot_id = e.snapshot_id
                        WHERE p.id = ?1 AND e.document_id = ?2)",
        params![project_id, document_id],
        |row| row.get::<_, i64>(0).map(|found| found == 1),
    )?;
    let job = if in_snapshot {
        let internal = new_id();
        let id = enqueue(
            tx,
            &NewJob {
                project_id,
                kind: "withdraw",
                actor_id: &actor.user_id,
                key_hash: &sha256_hex(format!("rag-internal\n{internal}").as_bytes()),
                payload_hash: &payload_hash(&["withdraw", document_id]),
                document_id: Some(document_id),
                draft_id: None,
                blob_hash: None,
                base_revision_id: doc.head_revision_id.as_deref(),
                source_revision_id: None,
                head_etag: "",
            },
        )?;
        Some(must_job(tx, &id)?)
    } else {
        None
    };
    audit::record(tx, &event, Outcome::Ok)?;
    let row =
        load_document(tx, project_id, document_id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    Ok(Ok((document_view(tx, row)?, job)))
}

/// Status of a job for the person who requested it, or a project admin.
pub fn get_job(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    job_id: &str,
) -> DocResult<JobView> {
    let role = match allow_read(conn, actor, project_id, Action::ViewProject)? {
        Ok(role) => role,
        Err(error) => return Ok(Err(error)),
    };
    let owner: Option<String> = conn
        .query_row(
            "SELECT actor_id FROM jobs WHERE id = ?1 AND project_id = ?2",
            params![job_id, project_id],
            |row| row.get(0),
        )
        .optional()?;
    match owner {
        Some(owner) if owner == actor.user_id || role == Role::ProjectAdmin => {
            Ok(Ok(must_job(conn, job_id)?))
        }
        _ => Ok(Err(rag_auth::AuthError::NotFound.into())),
    }
}

/// Cancels a job that has not finished, for the person who requested it or
/// a project admin. The worker advances a job one transaction at a time, so
/// it stops before its next step: what is being served does not change, and
/// the draft of a publish can be edited and published again. Cancelling
/// twice is the same as once.
///
/// A withdrawal is not cancelled: its document is gone from every read
/// already, the job only tidies up after it.
pub fn cancel_job(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    job_id: &str,
    request_id: Option<&str>,
) -> DocResult<JobView> {
    let job = match get_job(tx, actor, project_id, job_id)? {
        Ok(job) => job,
        Err(error) => return Ok(Err(error)),
    };
    if job.state == "cancelled" {
        return Ok(Ok(job));
    }
    if !PENDING.contains(&job.state.as_str()) {
        return Ok(Err(DocError::Conflict("job_finished")));
    }
    if job.kind == "withdraw" {
        return Ok(Err(DocError::Conflict("job_not_cancellable")));
    }
    tx.execute(
        &format!(
            "UPDATE jobs SET state = 'cancelled', error_code = 'cancelled_on_request',
                             updated_at = {NOW}
             WHERE id = ?1"
        ),
        [job_id],
    )?;
    if let Some(draft) = &job.draft_id {
        tx.execute(
            &format!(
                "UPDATE drafts SET state = 'open', updated_at = {NOW}
                 WHERE id = ?1 AND state = 'publishing'"
            ),
            [draft],
        )?;
    }
    tx.execute(
        &format!(
            "UPDATE outbox SET delivered_at = {NOW} WHERE job_id = ?1 AND delivered_at IS NULL"
        ),
        [job_id],
    )?;
    audit::record(
        tx,
        &Event {
            request_id,
            actor: Some(actor),
            action: "job.cancel",
            project_id: Some(project_id),
            object_id: Some(job.document_id.as_deref().unwrap_or(job_id)),
            ..Event::default()
        },
        Outcome::Ok,
    )?;
    Ok(Ok(must_job(tx, job_id)?))
}
