//! The publish worker (L03-T04): durable jobs advanced one transaction at
//! a time.
//!
//! ```text
//! queued ──claim──▶ indexing ──chunk set──▶ validating ──activate──▶ published
//!                                                   └──▶ conflict | cancelled
//! ```
//!
//! A pending job may also be cancelled between two steps
//! ([`crate::publish::cancel_job`]); the next step then finds no such job.
//!
//! A `sync` job ([`crate::sync`]) takes the same path for the whole
//! project: it may stay in `indexing` for several steps, and ends in
//! `published` with the active snapshot unchanged when nothing had to be
//! indexed again.
//!
//! Each arrow is one write transaction, so a crash (or a killed process)
//! between two arrows leaves a job that the next worker run resumes from
//! where it stopped; the steps are idempotent (chunk sets are reused, state
//! changes are conditional). Activation checks everything again (document
//! still active, head and ETag unchanged, approved rule relations) and then,
//! in the same transaction, writes the revision, moves the head, builds the
//! new snapshot from the active one and switches the project to it. Readers
//! therefore see the old snapshot or the new one, never a partial one, and
//! two jobs on different documents both survive: each copies the snapshot
//! that is active when it activates.

use rag_index::runs;
use rag_store::rusqlite::{self, Connection, OptionalExtension, Transaction, params};
use rag_store::{Store, StoreError};

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::service::{Origin, blob_text, head_view, load_document, must_draft};
use crate::{NOW, new_etag, new_id};

/// Where a test (or a debug Hub through `RAG_HUB_FAILPOINT`) stops the
/// worker, to prove that every step survives a crash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailPoint {
    /// After the claim is committed.
    AfterClaim,
    /// After the chunk set is committed.
    AfterIndex,
    /// Inside the activation transaction, after it wrote the revision and
    /// the snapshot: the transaction must roll back as a whole.
    DuringActivation,
}

impl FailPoint {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "after_claim" => Some(Self::AfterClaim),
            "after_index" => Some(Self::AfterIndex),
            "during_activation" => Some(Self::DuringActivation),
            _ => None,
        }
    }
}

/// What one call to [`step`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// No pending job.
    Idle,
    /// The job moved to `state`.
    Advanced { job_id: String, state: String },
}

#[derive(Debug, thiserror::Error)]
pub enum WorkerError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("stopped at fail point {0:?}")]
    FailPoint(FailPoint),
}

/// A fail point to stop at. Without `exit_code` the step returns
/// [`WorkerError::FailPoint`] (the activation transaction rolls back); with
/// it the process exits on the spot, as a kill would, and the database
/// recovers on the next start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fail {
    pub at: FailPoint,
    pub exit_code: Option<i32>,
}

impl Fail {
    fn hit(self, at: FailPoint) -> bool {
        if self.at != at {
            return false;
        }
        if let Some(code) = self.exit_code {
            std::process::exit(code);
        }
        true
    }
}

pub(crate) struct JobRow {
    pub(crate) id: String,
    pub(crate) project_id: String,
    kind: String,
    state: String,
    actor_id: String,
    /// Empty for a sync of the whole project.
    document_id: String,
    draft_id: Option<String>,
    blob_hash: Option<String>,
    base_revision_id: Option<String>,
    head_etag: String,
    chunk_set_id: Option<String>,
    source_revision_id: Option<String>,
}

fn next_job(conn: &Connection) -> rusqlite::Result<Option<JobRow>> {
    conn.query_row(
        "SELECT id, project_id, kind, state, actor_id, coalesce(document_id, ''), draft_id, blob_hash,
                base_revision_id, coalesce(head_etag, ''), chunk_set_id, source_revision_id
         FROM jobs WHERE state IN ('queued', 'indexing', 'validating')
         ORDER BY created_at, id LIMIT 1",
        [],
        |row| {
            Ok(JobRow {
                id: row.get(0)?,
                project_id: row.get(1)?,
                kind: row.get(2)?,
                state: row.get(3)?,
                actor_id: row.get(4)?,
                document_id: row.get(5)?,
                draft_id: row.get(6)?,
                blob_hash: row.get(7)?,
                base_revision_id: row.get(8)?,
                head_etag: row.get(9)?,
                chunk_set_id: row.get(10)?,
                source_revision_id: row.get(11)?,
            })
        },
    )
    .optional()
}

pub(crate) fn set_state(tx: &Transaction<'_>, job: &JobRow, state: &str) -> rusqlite::Result<()> {
    tx.execute(
        &format!("UPDATE jobs SET state = ?2, updated_at = {NOW} WHERE id = ?1 AND state = ?3"),
        params![job.id, state, job.state],
    )?;
    Ok(())
}

/// Ends a job without publishing; its draft (if any) goes back to `draft`.
fn finish(
    tx: &Transaction<'_>,
    job: &JobRow,
    state: &str,
    error_code: &str,
    draft: &str,
) -> rusqlite::Result<String> {
    tx.execute(
        &format!(
            "UPDATE jobs SET state = ?2, error_code = ?3, updated_at = {NOW}
             WHERE id = ?1 AND state IN ('indexing', 'validating')"
        ),
        params![job.id, state, error_code],
    )?;
    if let Some(draft_id) = &job.draft_id {
        tx.execute(
            &format!(
                "UPDATE drafts SET state = ?2, updated_at = {NOW}
                 WHERE id = ?1 AND state = 'publishing'"
            ),
            params![draft_id, draft],
        )?;
    }
    deliver(tx, job)?;
    system_audit(
        tx,
        job,
        "document.publish.result",
        Some(error_code),
        "error",
    )?;
    Ok(state.to_owned())
}

pub(crate) fn deliver(tx: &Transaction<'_>, job: &JobRow) -> rusqlite::Result<()> {
    tx.execute(
        &format!(
            "UPDATE outbox SET delivered_at = {NOW} WHERE job_id = ?1 AND delivered_at IS NULL"
        ),
        [&job.id],
    )?;
    Ok(())
}

pub(crate) fn system_audit(
    tx: &Transaction<'_>,
    job: &JobRow,
    action: &str,
    reason: Option<&str>,
    result: &str,
) -> rusqlite::Result<()> {
    tx.execute(
        &format!(
            "INSERT INTO audit (at_utc, actor_kind, actor_id, action, project_id, object_id,
                                revision_id, result, reason)
             VALUES ({NOW}, 'system', NULL, ?1, ?2, nullif(?3, ''),
                     (SELECT result_revision_id FROM jobs WHERE id = ?4), ?5, ?6)"
        ),
        params![
            action,
            job.project_id,
            job.document_id,
            job.id,
            result,
            reason
        ],
    )?;
    Ok(())
}

/// Builds the next snapshot from the active one: every entry but
/// `document_id`, plus `entry` when given. Activates it and retires the
/// previous one. Returns the new snapshot id.
pub(crate) fn activate_snapshot(
    tx: &Transaction<'_>,
    project_id: &str,
    document_id: &str,
    entry: Option<(&str, &str)>,
) -> rusqlite::Result<String> {
    let previous: Option<String> = tx.query_row(
        "SELECT active_snapshot_id FROM projects WHERE id = ?1",
        [project_id],
        |row| row.get(0),
    )?;
    let snapshot = new_id();
    tx.execute(
        &format!(
            "INSERT INTO snapshots (id, project_id, parent_snapshot_id, state, created_at, activated_at)
             VALUES (?1, ?2, ?3, 'active', {NOW}, {NOW})"
        ),
        params![snapshot, project_id, previous],
    )?;
    if let Some(previous) = &previous {
        tx.execute(
            "INSERT INTO snapshot_entries (snapshot_id, document_id, revision_id, chunk_set_id)
             SELECT ?1, document_id, revision_id, chunk_set_id FROM snapshot_entries
             WHERE snapshot_id = ?2 AND document_id <> ?3",
            params![snapshot, previous, document_id],
        )?;
        tx.execute(
            "UPDATE snapshots SET state = 'retired' WHERE id = ?1",
            [previous],
        )?;
    }
    if let Some((revision_id, chunk_set_id)) = entry {
        tx.execute(
            "INSERT INTO snapshot_entries (snapshot_id, document_id, revision_id, chunk_set_id)
             VALUES (?1, ?2, ?3, ?4)",
            params![snapshot, document_id, revision_id, chunk_set_id],
        )?;
    }
    tx.execute(
        "UPDATE projects SET active_snapshot_id = ?2 WHERE id = ?1",
        params![project_id, snapshot],
    )?;
    Ok(snapshot)
}

/// The chunk set the active snapshot serves the document from.
fn served_set(
    tx: &Transaction<'_>,
    project_id: &str,
    document_id: &str,
) -> rusqlite::Result<Option<String>> {
    tx.query_row(
        "SELECT e.chunk_set_id FROM projects p
         JOIN snapshot_entries e ON e.snapshot_id = p.active_snapshot_id
         WHERE p.id = ?1 AND e.document_id = ?2",
        params![project_id, document_id],
        |row| row.get(0),
    )
    .optional()
}

fn index(tx: &Transaction<'_>, job: &JobRow) -> rusqlite::Result<String> {
    if job.kind == "sync" {
        return crate::sync::index(tx, job);
    }
    if job.kind == "withdraw" {
        set_state(tx, job, "validating")?;
        return Ok("validating".into());
    }
    let (Some(blob), Some(doc)) = (
        &job.blob_hash,
        load_document(tx, &job.project_id, &job.document_id)?,
    ) else {
        return finish(tx, job, "failed", "document_missing", "open");
    };
    let text = blob_text(tx, blob)?;
    let set = rag_index::ensure_chunk_set(
        tx,
        &job.project_id,
        blob,
        &doc.path,
        doc.media_type == "text/markdown",
        &text,
    )?;
    tx.execute(
        &format!(
            "UPDATE jobs SET chunk_set_id = ?2, state = 'validating', updated_at = {NOW}
             WHERE id = ?1 AND state = 'indexing'"
        ),
        params![job.id, set.id],
    )?;
    let previous = served_set(tx, &job.project_id, &doc.id)?;
    runs::indexed(tx, &job.id, &job.project_id, &set, previous.as_deref())?;
    Ok("validating".into())
}

/// Error used to roll back the activation at [`FailPoint::DuringActivation`].
fn fail_point_error() -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure("worker fail point".into())
}

fn activate(
    tx: &Transaction<'_>,
    job: &JobRow,
    fail: Option<Fail>,
    stopped: &AtomicBool,
) -> rusqlite::Result<String> {
    if job.kind == "sync" {
        return crate::sync::activate(tx, job);
    }
    let Some(doc) = load_document(tx, &job.project_id, &job.document_id)? else {
        return finish(tx, job, "failed", "document_missing", "discarded");
    };
    if job.kind == "withdraw" {
        if let Some(set) = served_set(tx, &job.project_id, &job.document_id)? {
            runs::withdrawn(tx, &job.id, runs::dropped(tx, &set, None)?)?;
        }
        let snapshot = activate_snapshot(tx, &job.project_id, &job.document_id, None)?;
        tx.execute(
            &format!(
                "UPDATE jobs SET state = 'published', result_snapshot_id = ?2, updated_at = {NOW}
                 WHERE id = ?1 AND state = 'validating'"
            ),
            params![job.id, snapshot],
        )?;
        deliver(tx, job)?;
        return Ok("published".into());
    }
    if doc.state != "active" {
        return finish(tx, job, "cancelled", "document_withdrawn", "discarded");
    }
    if doc.etag != job.head_etag || doc.head_revision_id != job.base_revision_id {
        return finish(tx, job, "conflict", "base_changed", "open");
    }
    if let Some(code) = crate::rules::publish_conflict(tx, &job.project_id, &doc.id)? {
        return finish(tx, job, "conflict", code, "open");
    }
    if let Some(code) = crate::profiles::needs_approval(tx, &doc.id)? {
        return finish(tx, job, "conflict", code, "open");
    }
    let (Some(blob), Some(chunk_set)) = (&job.blob_hash, &job.chunk_set_id) else {
        return finish(tx, job, "failed", "not_indexed", "open");
    };
    let author: String = match &job.draft_id {
        Some(draft) => tx.query_row(
            "SELECT author_id FROM drafts WHERE id = ?1",
            [draft],
            |row| row.get(0),
        )?,
        None => job.actor_id.clone(),
    };
    // The text of a rollback is the one of the revision it returns to, mark
    // included; the revision itself is a new one.
    let draft = match &job.draft_id {
        Some(id) => Some(must_draft(tx, id)?),
        None => None,
    };
    let restored_from = match &draft {
        Some(draft) => draft.restored_from.clone(),
        None => job.source_revision_id.clone(),
    };
    let origin = match (&restored_from, draft) {
        (Some(revision), _) => Origin {
            source: "rollback".into(),
            ..head_view(tx, revision)?.origin
        },
        (None, Some(draft)) => draft.origin,
        (None, None) => Origin::web(),
    };
    let (git_commit, git_modified) = origin.git_columns();
    let revision = new_id();
    tx.execute(
        &format!(
            "INSERT INTO revisions (id, document_id, parent_revision_id, author_id, blob_hash, state,
                                    source, created_at, published_at, git_commit, git_modified,
                                    restored_from)
             VALUES (?1, ?2, ?3, ?4, ?5, 'published', ?6, {NOW}, {NOW}, ?7, ?8, ?9)"
        ),
        params![
            revision,
            doc.id,
            doc.head_revision_id,
            author,
            blob,
            origin.source,
            git_commit,
            git_modified,
            restored_from
        ],
    )?;
    if let Some(previous) = &doc.head_revision_id {
        tx.execute(
            "UPDATE revisions SET state = 'superseded' WHERE id = ?1 AND state = 'published'",
            [previous],
        )?;
    }
    tx.execute(
        &format!(
            "UPDATE documents SET head_revision_id = ?2, etag = ?3, updated_at = {NOW} WHERE id = ?1"
        ),
        params![doc.id, revision, new_etag()?],
    )?;
    if let Some(draft) = &job.draft_id {
        tx.execute(
            &format!("UPDATE drafts SET state = 'published', updated_at = {NOW} WHERE id = ?1"),
            [draft],
        )?;
    }
    let snapshot = activate_snapshot(tx, &job.project_id, &doc.id, Some((&revision, chunk_set)))?;
    if fail.is_some_and(|fail| fail.hit(FailPoint::DuringActivation)) {
        stopped.store(true, Ordering::Release);
        return Err(fail_point_error());
    }
    tx.execute(
        &format!(
            "UPDATE jobs SET state = 'published', result_revision_id = ?2, result_snapshot_id = ?3,
                             updated_at = {NOW}
             WHERE id = ?1 AND state = 'validating'"
        ),
        params![job.id, revision, snapshot],
    )?;
    deliver(tx, job)?;
    system_audit(tx, job, "document.publish.result", None, "ok")?;
    Ok("published".into())
}

/// Advances the oldest pending job by one step, in one transaction.
pub fn step(store: &Store, fail: Option<Fail>) -> Result<Step, WorkerError> {
    let stopped = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stopped);
    let outcome = store.write(move |tx| {
        let Some(job) = next_job(tx)? else {
            return Ok(None);
        };
        let state = match job.state.as_str() {
            "queued" => {
                tx.execute(
                    &format!(
                        "UPDATE jobs SET state = 'indexing', attempt = attempt + 1, updated_at = {NOW}
                         WHERE id = ?1 AND state = 'queued'"
                    ),
                    [&job.id],
                )?;
                "indexing".to_owned()
            }
            "indexing" => index(tx, &job)?,
            _ => activate(tx, &job, fail, &flag)?,
        };
        Ok(Some((job.id, job.state, state)))
    });
    if stopped.load(Ordering::Acquire) {
        return Err(WorkerError::FailPoint(FailPoint::DuringActivation));
    }
    let Some((job_id, from, state)) = outcome? else {
        return Ok(Step::Idle);
    };
    if let Some(fail) = fail {
        let at = match from.as_str() {
            "queued" => Some(FailPoint::AfterClaim),
            "indexing" => Some(FailPoint::AfterIndex),
            _ => None,
        };
        if let Some(at) = at
            && fail.hit(at)
        {
            return Err(WorkerError::FailPoint(at));
        }
    }
    Ok(Step::Advanced { job_id, state })
}

/// Runs [`step`] until no job is pending (at most `limit` steps).
pub fn run_until_idle(store: &Store, limit: usize) -> Result<usize, WorkerError> {
    for done in 0..limit {
        if step(store, None)? == Step::Idle {
            return Ok(done);
        }
    }
    Ok(limit)
}
