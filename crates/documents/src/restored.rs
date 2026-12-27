//! What a library needs before it is served again from a backup (L14):
//! nothing half done goes on by itself, a document withdrawn after the
//! backup is withdrawn here too, and every project gets a snapshot of its
//! own that no client has seen.

use rag_store::rusqlite::{self, Transaction, params};

use crate::{NOW, new_etag, new_id};

/// Error code of a job that was running when the backup was made.
pub const INTERRUPTED: &str = "library_restored";

/// Ends every unfinished job. What it wanted to publish is a draft again,
/// for its author to look at and publish. Returns how many there were.
pub fn stop_jobs(tx: &Transaction<'_>) -> rusqlite::Result<usize> {
    let jobs = tx.execute(
        &format!(
            "UPDATE jobs SET state = 'cancelled', error_code = ?1, updated_at = {NOW}
             WHERE state IN ('queued', 'indexing', 'validating')"
        ),
        [INTERRUPTED],
    )?;
    tx.execute(
        &format!("UPDATE drafts SET state = 'open', updated_at = {NOW} WHERE state = 'publishing'"),
        [],
    )?;
    tx.execute(
        &format!("UPDATE outbox SET delivered_at = {NOW} WHERE delivered_at IS NULL"),
        [],
    )?;
    Ok(jobs)
}

/// Repeats a withdrawal that happened after the backup. `false` when the
/// document is withdrawn already. Call [`fresh_snapshot`] afterwards.
pub fn withdraw_again(
    tx: &Transaction<'_>,
    document_id: &str,
    at: &str,
    reason: &str,
) -> rusqlite::Result<bool> {
    let changed = tx.execute(
        &format!(
            "UPDATE documents SET state = 'withdrawn', withdrawn_at = ?2, withdrawn_reason = ?3,
                                  etag = ?4, updated_at = {NOW}
             WHERE id = ?1 AND state = 'active'"
        ),
        params![document_id, at, reason, new_etag()?],
    )?;
    if changed == 0 {
        return Ok(false);
    }
    tx.execute(
        "UPDATE revisions SET state = 'withdrawn'
         WHERE id = (SELECT head_revision_id FROM documents WHERE id = ?1)",
        [document_id],
    )?;
    tx.execute(
        &format!(
            "UPDATE drafts SET state = 'discarded', updated_at = {NOW}
             WHERE document_id = ?1 AND state IN ('open', 'publishing')"
        ),
        [document_id],
    )?;
    Ok(true)
}

/// Replaces the active snapshot of a project by a new one with the same
/// chunks, without withdrawn documents. `None` when nothing was published.
pub fn fresh_snapshot(tx: &Transaction<'_>, project_id: &str) -> rusqlite::Result<Option<String>> {
    let previous: Option<String> = tx.query_row(
        "SELECT active_snapshot_id FROM projects WHERE id = ?1",
        [project_id],
        |row| row.get(0),
    )?;
    let Some(previous) = previous else {
        return Ok(None);
    };
    let snapshot = new_id();
    tx.execute(
        &format!(
            "INSERT INTO snapshots (id, project_id, parent_snapshot_id, state, created_at, activated_at)
             VALUES (?1, ?2, ?3, 'active', {NOW}, {NOW})"
        ),
        params![snapshot, project_id, previous],
    )?;
    tx.execute(
        "INSERT INTO snapshot_entries (snapshot_id, document_id, revision_id, chunk_set_id)
         SELECT ?1, e.document_id, e.revision_id, e.chunk_set_id
         FROM snapshot_entries e JOIN documents d ON d.id = e.document_id
         WHERE e.snapshot_id = ?2 AND d.state = 'active'",
        params![snapshot, previous],
    )?;
    tx.execute(
        "UPDATE snapshots SET state = 'retired' WHERE id = ?1",
        [&previous],
    )?;
    tx.execute(
        "UPDATE projects SET active_snapshot_id = ?2 WHERE id = ?1",
        params![project_id, snapshot],
    )?;
    Ok(Some(snapshot))
}
