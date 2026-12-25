//! What every indexing run did (L08-T01): one row per job (publish,
//! rollback, withdrawal, sync) and per change of the embedding model, with
//! counts only. The chunk counts are written when the run indexes; the
//! vector counts grow while the embedding worker fills in what is missing,
//! so making an index and reusing one stay two separate figures, both apart
//! from what is sent to an AI client.

use rag_store::rusqlite::{self, Connection, OptionalExtension, Row, Transaction, params};

use crate::ChunkSet;

const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')";

/// Chunks served by a run, and what became of them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChunkCounts {
    pub total: i64,
    /// In no earlier chunk set of the project.
    pub new: i64,
    pub reused: i64,
    /// Served before this run, not after it.
    pub removed: i64,
}

/// Document vectors of a run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VectorCounts {
    /// Inputs sent to the model.
    pub created: i64,
    /// Chunks linked to a vector that already existed.
    pub reused: i64,
    /// Batches that failed (they are tried again), and the last code.
    pub failures: i64,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunView {
    pub id: String,
    /// `publish`, `rollback`, `withdraw`, `sync` or `model`.
    pub kind: String,
    /// The job's state; a change of model has no job and is `published`.
    pub state: String,
    pub error_code: Option<String>,
    pub document_id: Option<String>,
    pub path: Option<String>,
    pub model_id: Option<String>,
    pub snapshot_id: Option<String>,
    pub chunks: ChunkCounts,
    pub vectors: VectorCounts,
    pub created_at: String,
    pub updated_at: String,
}

/// Records a run for a job just accepted.
pub fn start(
    tx: &Transaction<'_>,
    job_id: &str,
    project_id: &str,
    kind: &str,
    document_id: Option<&str>,
) -> rusqlite::Result<()> {
    tx.execute(
        &format!(
            "INSERT INTO index_runs (id, project_id, kind, job_id, document_id, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?1, ?4, {NOW}, {NOW})"
        ),
        params![job_id, project_id, kind, document_id],
    )?;
    Ok(())
}

/// A model was published: one run per project that serves anything. Vectors
/// a project already has under that model count as reused at once.
pub fn start_for_model(tx: &Transaction<'_>, model_id: &str) -> rusqlite::Result<usize> {
    tx.execute(
        &format!(
            "INSERT INTO index_runs (id, project_id, kind, model_id, chunks_total, chunks_reused,
                                     vectors_reused, created_at, updated_at)
             SELECT 'model-' || lower(hex(randomblob(16))), p.id, 'model', ?1, n.chunks, n.chunks,
                    n.linked, {NOW}, {NOW}
             FROM projects p
             JOIN (SELECT p2.id AS project_id, count(*) AS chunks,
                          count(ce.chunk_pk) AS linked
                   FROM projects p2
                   JOIN snapshot_entries e ON e.snapshot_id = p2.active_snapshot_id
                   JOIN chunks c ON c.chunk_set_id = e.chunk_set_id
                   LEFT JOIN chunk_embeddings ce ON ce.chunk_pk = c.pk AND ce.model_id = ?1
                   GROUP BY p2.id) n ON n.project_id = p.id"
        ),
        [model_id],
    )
}

/// Chunks of `set_id` with a vector under the active model.
fn linked(conn: &Connection, set_id: &str) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT count(*) FROM chunks c
         JOIN chunk_embeddings ce ON ce.chunk_pk = c.pk
         JOIN embedding_models m ON m.id = ce.model_id AND m.state = 'active'
         WHERE c.chunk_set_id = ?1",
        [set_id],
        |row| row.get(0),
    )
}

/// Chunks of `set_id` whose input is in no other chunk set of the project.
fn unseen(conn: &Connection, project_id: &str, set_id: &str) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT count(*) FROM chunks c
         WHERE c.chunk_set_id = ?2 AND NOT EXISTS (
             SELECT 1 FROM chunks o JOIN chunk_sets s ON s.id = o.chunk_set_id
             WHERE o.input_hash = c.input_hash AND o.chunk_set_id <> ?2 AND s.project_id = ?1)",
        params![project_id, set_id],
        |row| row.get(0),
    )
}

/// Chunks of `old` whose input is not in `new` (all of them for `None`).
pub fn dropped(conn: &Connection, old: &str, new: Option<&str>) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT count(*) FROM chunks c
         WHERE c.chunk_set_id = ?1 AND NOT EXISTS (
             SELECT 1 FROM chunks n WHERE n.input_hash = c.input_hash AND n.chunk_set_id = ?2)",
        params![old, new],
        |row| row.get(0),
    )
}

/// The counts of a publish or rollback once its chunk set exists.
/// `previous` is the chunk set the document is served from now. Repeating
/// it after a crash gives the same row.
pub fn indexed(
    tx: &Transaction<'_>,
    run_id: &str,
    project_id: &str,
    set: &ChunkSet,
    previous: Option<&str>,
) -> rusqlite::Result<()> {
    let total = i64::try_from(set.chunk_count).unwrap_or(i64::MAX);
    let new = if set.created {
        unseen(tx, project_id, &set.id)?
    } else {
        0
    };
    let removed = match previous {
        Some(previous) => dropped(tx, previous, Some(&set.id))?,
        None => 0,
    };
    tx.execute(
        &format!(
            "UPDATE index_runs SET chunk_set_id = ?2, chunks_total = ?3, chunks_new = ?4,
                                   chunks_reused = ?3 - ?4, chunks_removed = ?5,
                                   vectors_reused = ?6, updated_at = {NOW}
             WHERE id = ?1"
        ),
        params![run_id, set.id, total, new, removed, linked(tx, &set.id)?],
    )?;
    Ok(())
}

/// Adds the chunks a sync wrote (it may take several transactions).
pub fn add_new_chunks(tx: &Transaction<'_>, run_id: &str, new: usize) -> rusqlite::Result<()> {
    tx.execute(
        &format!(
            "UPDATE index_runs SET chunks_new = chunks_new + ?2, updated_at = {NOW} WHERE id = ?1"
        ),
        params![run_id, i64::try_from(new).unwrap_or(i64::MAX)],
    )?;
    Ok(())
}

/// Ends a sync: the project now serves `total` chunks.
pub fn synced(
    tx: &Transaction<'_>,
    run_id: &str,
    project_id: &str,
    removed: i64,
) -> rusqlite::Result<()> {
    tx.execute(
        &format!(
            "UPDATE index_runs SET (chunks_total, vectors_reused) = (
                 SELECT count(*), max(count(m.id) - index_runs.vectors_created, 0)
                 FROM projects p
                 JOIN snapshot_entries e ON e.snapshot_id = p.active_snapshot_id
                 JOIN chunks c ON c.chunk_set_id = e.chunk_set_id
                 LEFT JOIN chunk_embeddings ce ON ce.chunk_pk = c.pk AND ce.model_id =
                     (SELECT id FROM embedding_models WHERE state = 'active')
                 LEFT JOIN embedding_models m ON m.id = ce.model_id
                 WHERE p.id = ?2),
                 chunks_removed = ?3, updated_at = {NOW}
             WHERE id = ?1"
        ),
        params![run_id, project_id, removed],
    )?;
    tx.execute(
        "UPDATE index_runs SET chunks_reused = max(chunks_total - chunks_new, 0) WHERE id = ?1",
        [run_id],
    )?;
    Ok(())
}

/// A withdrawal took `removed` chunks out of the project.
pub fn withdrawn(tx: &Transaction<'_>, run_id: &str, removed: i64) -> rusqlite::Result<()> {
    tx.execute(
        &format!("UPDATE index_runs SET chunks_removed = ?2, updated_at = {NOW} WHERE id = ?1"),
        params![run_id, removed],
    )?;
    Ok(())
}

/// The run that vectors of `set_id` count for: the latest one that serves
/// this chunk set, or that covers the whole project.
const RUN_OF_SET: &str = "(SELECT max(seq) FROM index_runs
     WHERE project_id = ?1 AND (chunk_set_id = ?2 OR kind IN ('sync', 'model')))";

pub fn add_vectors(
    tx: &Transaction<'_>,
    project_id: &str,
    set_id: &str,
    created: i64,
    reused: i64,
) -> rusqlite::Result<()> {
    tx.execute(
        &format!(
            "UPDATE index_runs SET vectors_created = vectors_created + ?3,
                                   vectors_reused = vectors_reused + ?4, updated_at = {NOW}
             WHERE seq = {RUN_OF_SET}"
        ),
        params![project_id, set_id, created, reused],
    )?;
    Ok(())
}

/// A batch with chunks of `set_id` could not be embedded.
pub fn vector_failure(
    tx: &Transaction<'_>,
    project_id: &str,
    set_id: &str,
    code: &str,
) -> rusqlite::Result<()> {
    tx.execute(
        &format!(
            "UPDATE index_runs SET vector_failures = vector_failures + 1, vector_error = ?3,
                                   updated_at = {NOW}
             WHERE seq = {RUN_OF_SET}"
        ),
        params![project_id, set_id, code],
    )?;
    Ok(())
}

const SELECT: &str =
    "SELECT r.id, r.kind, coalesce(j.state, 'published'), j.error_code, r.document_id,
        d.path, r.model_id, j.result_snapshot_id, r.chunks_total, r.chunks_new, r.chunks_reused,
        r.chunks_removed, r.vectors_created, r.vectors_reused, r.vector_failures, r.vector_error,
        r.created_at, max(r.updated_at, coalesce(j.updated_at, r.updated_at))
     FROM index_runs r
     LEFT JOIN jobs j ON j.id = r.job_id
     LEFT JOIN documents d ON d.id = r.document_id";

fn view(row: &Row<'_>) -> rusqlite::Result<RunView> {
    Ok(RunView {
        id: row.get(0)?,
        kind: row.get(1)?,
        state: row.get(2)?,
        error_code: row.get(3)?,
        document_id: row.get(4)?,
        path: row.get(5)?,
        model_id: row.get(6)?,
        snapshot_id: row.get(7)?,
        chunks: ChunkCounts {
            total: row.get(8)?,
            new: row.get(9)?,
            reused: row.get(10)?,
            removed: row.get(11)?,
        },
        vectors: VectorCounts {
            created: row.get(12)?,
            reused: row.get(13)?,
            failures: row.get(14)?,
            error_code: row.get(15)?,
        },
        created_at: row.get(16)?,
        updated_at: row.get(17)?,
    })
}

/// The project's latest runs, newest first.
pub fn list(conn: &Connection, project_id: &str, limit: usize) -> rusqlite::Result<Vec<RunView>> {
    let mut stmt = conn.prepare(&format!(
        "{SELECT} WHERE r.project_id = ?1 ORDER BY r.seq DESC LIMIT ?2"
    ))?;
    let rows = stmt.query_map(
        params![project_id, i64::try_from(limit).unwrap_or(i64::MAX)],
        view,
    )?;
    rows.collect()
}

pub fn get(conn: &Connection, project_id: &str, id: &str) -> rusqlite::Result<Option<RunView>> {
    conn.query_row(
        &format!("{SELECT} WHERE r.project_id = ?1 AND r.id = ?2"),
        params![project_id, id],
        view,
    )
    .optional()
}
