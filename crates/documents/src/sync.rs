//! Syncing a project's index on request (L08-T01, PLAN 4.2
//! `POST P/index-runs`).
//!
//! The source of a sync is what is already published: every active
//! document's head revision. It never reads a draft and never activates a
//! revision. For each document it looks for the chunk set of (content,
//! path, chunker) and only builds the ones that are missing or incomplete,
//! for example after an update of the Hub changed the chunker. Same
//! content and same configuration therefore index nothing, keep the active
//! snapshot, and leave the embedding worker without work. Vectors that are
//! still missing are filled in by that worker as after any other run.
//!
//! One sync at a time per project; only project admins may ask for one.

use std::collections::BTreeMap;

use rag_auth::Principal;
use rag_auth::audit::{self, Event, Outcome};
use rag_auth::policy::Action;
use rag_index::runs;
use rag_store::rusqlite::{self, Connection, OptionalExtension, Transaction, params};

use crate::publish::{Accepted, NewJob, enqueue, key_hash, must_job, payload_hash, replay};
use crate::service::{allow_read, allow_write, blob_text};
use crate::worker::{JobRow, deliver, set_state, system_audit};
use crate::{DocError, DocResult, NOW, new_id};

/// Chunk sets built per transaction, so that other writes get their turn.
const SETS_PER_STEP: usize = 10;

/// Accepts a request to sync the project's index.
pub fn request_sync(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    idempotency_key: Option<&str>,
    request_id: Option<&str>,
) -> DocResult<Accepted> {
    let event = Event {
        request_id,
        actor: Some(actor),
        action: "index.sync",
        project_id: Some(project_id),
        ..Event::default()
    };
    if let Err(error) = allow_write(tx, actor, project_id, Action::ManageIndex, &event)? {
        return Ok(Err(error));
    }
    let key = match key_hash(idempotency_key) {
        Ok(key) => key,
        Err(error) => return Ok(Err(error)),
    };
    let payload = payload_hash(&["sync"]);
    if let Some(found) = replay(tx, project_id, actor, &key, &payload)? {
        return Ok(found.map(|job| Accepted {
            job,
            replayed: true,
        }));
    }
    if running(tx, project_id)?.is_some() {
        return Ok(Err(DocError::Conflict("sync_in_progress")));
    }
    let job_id = enqueue(
        tx,
        &NewJob {
            project_id,
            kind: "sync",
            actor_id: &actor.user_id,
            key_hash: &key,
            payload_hash: &payload,
            document_id: None,
            draft_id: None,
            blob_hash: None,
            base_revision_id: None,
            source_revision_id: None,
            head_etag: "",
        },
    )?;
    audit::record(tx, &event, Outcome::Ok)?;
    Ok(Ok(Accepted {
        job: must_job(tx, &job_id)?,
        replayed: false,
    }))
}

/// The project's sync job that is not finished, if any.
pub fn running(conn: &Connection, project_id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT id FROM jobs WHERE project_id = ?1 AND kind = 'sync'
           AND state IN ('queued', 'indexing', 'validating')
         ORDER BY created_at LIMIT 1",
        [project_id],
        |row| row.get(0),
    )
    .optional()
}

/// The project's index as its admins see it: the whole project, not one
/// reader's scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexOverview {
    pub snapshot_id: Option<String>,
    pub activated_at: Option<String>,
    pub documents: i64,
    pub chunks: i64,
    /// Chunks served without a vector under the active model; `None`
    /// without an active model.
    pub vectors_pending: Option<i64>,
    /// Jobs of the project not finished yet, of any kind.
    pub jobs_pending: i64,
    pub sync_job_id: Option<String>,
    pub runs: Vec<runs::RunView>,
}

/// Whether the actor manages the project's index, as every read here asks.
pub fn may_manage(conn: &Connection, actor: &Principal, project_id: &str) -> DocResult<()> {
    Ok(allow_read(conn, actor, project_id, Action::ManageIndex)?.map(|_| ()))
}

pub fn overview(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    limit: usize,
) -> DocResult<IndexOverview> {
    if let Err(error) = allow_read(conn, actor, project_id, Action::ManageIndex)? {
        return Ok(Err(error));
    }
    let (snapshot_id, activated_at): (Option<String>, Option<String>) = conn.query_row(
        "SELECT p.active_snapshot_id, s.activated_at
         FROM projects p LEFT JOIN snapshots s ON s.id = p.active_snapshot_id WHERE p.id = ?1",
        [project_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let model: Option<String> = conn
        .query_row(
            "SELECT id FROM embedding_models WHERE state = 'active'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let documents = conn.query_row(
        "SELECT count(*) FROM snapshot_entries WHERE snapshot_id = ?1",
        [&snapshot_id],
        |row| row.get(0),
    )?;
    let (chunks, linked): (i64, i64) = conn.query_row(
        "SELECT count(*), count(ce.chunk_pk)
         FROM snapshot_entries e
         JOIN chunks c ON c.chunk_set_id = e.chunk_set_id
         LEFT JOIN chunk_embeddings ce ON ce.chunk_pk = c.pk AND ce.model_id = ?2
         WHERE e.snapshot_id = ?1",
        params![snapshot_id, model],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let jobs_pending = conn.query_row(
        "SELECT count(*) FROM jobs WHERE project_id = ?1
           AND state IN ('queued', 'indexing', 'validating')",
        [project_id],
        |row| row.get(0),
    )?;
    Ok(Ok(IndexOverview {
        snapshot_id,
        activated_at,
        documents,
        chunks,
        vectors_pending: model.map(|_| chunks - linked),
        jobs_pending,
        sync_job_id: running(conn, project_id)?,
        runs: runs::list(conn, project_id, limit)?,
    }))
}

/// One run, for the project's admins.
pub fn get_run(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
    run_id: &str,
) -> DocResult<runs::RunView> {
    if let Err(error) = allow_read(conn, actor, project_id, Action::ManageIndex)? {
        return Ok(Err(error));
    }
    Ok(runs::get(conn, project_id, run_id)?.ok_or(rag_auth::AuthError::NotFound.into()))
}

/// What a document must be served from.
struct Source {
    document_id: String,
    revision_id: String,
    path: String,
    markdown: bool,
    blob_hash: String,
}

fn sources(tx: &Transaction<'_>, project_id: &str) -> rusqlite::Result<Vec<Source>> {
    let mut stmt = tx.prepare(
        "SELECT d.id, r.id, d.path, d.media_type, r.blob_hash
         FROM documents d JOIN revisions r ON r.id = d.head_revision_id
         WHERE d.project_id = ?1 AND d.state = 'active' ORDER BY d.path, d.id",
    )?;
    stmt.query_map([project_id], |row| {
        Ok(Source {
            document_id: row.get(0)?,
            revision_id: row.get(1)?,
            path: row.get(2)?,
            markdown: row.get::<_, String>(3)? == "text/markdown",
            blob_hash: row.get(4)?,
        })
    })?
    .collect()
}

/// Builds the chunk sets that are missing or incomplete, at most
/// [`SETS_PER_STEP`]; the job stays in `indexing` until none is left.
pub(crate) fn index(tx: &Transaction<'_>, job: &JobRow) -> rusqlite::Result<String> {
    let mut built = 0;
    let mut chunks = 0;
    for source in sources(tx, &job.project_id)? {
        let id = rag_index::chunk_set_id(&job.project_id, &source.blob_hash, &source.path);
        if rag_index::chunk_set_is_whole(tx, &id)? {
            continue;
        }
        if built == SETS_PER_STEP {
            runs::add_new_chunks(tx, &job.id, chunks)?;
            return Ok("indexing".into());
        }
        let text = blob_text(tx, &source.blob_hash)?;
        let set = rag_index::ensure_chunk_set(
            tx,
            &job.project_id,
            &source.blob_hash,
            &source.path,
            source.markdown,
            &text,
        )?;
        chunks += if set.created {
            set.chunk_count
        } else {
            rag_index::rebuild_chunk_set(tx, &set.id, &source.path, source.markdown, &text)?
        };
        built += 1;
    }
    runs::add_new_chunks(tx, &job.id, chunks)?;
    set_state(tx, job, "validating")?;
    Ok("validating".into())
}

/// Serves every source from its chunk set: a new snapshot if that changes
/// anything, else the one that is active already.
pub(crate) fn activate(tx: &Transaction<'_>, job: &JobRow) -> rusqlite::Result<String> {
    let current: Option<String> = tx.query_row(
        "SELECT active_snapshot_id FROM projects WHERE id = ?1",
        [&job.project_id],
        |row| row.get(0),
    )?;
    // document -> (revision, chunk set)
    let served: BTreeMap<String, (String, String)> = {
        let mut stmt = tx.prepare(
            "SELECT document_id, revision_id, chunk_set_id FROM snapshot_entries
             WHERE snapshot_id = ?1",
        )?;
        stmt.query_map([&current], |row| {
            Ok((row.get(0)?, (row.get(1)?, row.get(2)?)))
        })?
        .collect::<Result<_, _>>()?
    };
    let mut wanted = BTreeMap::new();
    for source in sources(tx, &job.project_id)? {
        let id = rag_index::chunk_set_id(&job.project_id, &source.blob_hash, &source.path);
        if !rag_index::chunk_set_is_whole(tx, &id)? {
            // Published since the last step: index it first.
            set_state(tx, job, "indexing")?;
            return Ok("indexing".into());
        }
        wanted.insert(source.document_id, (source.revision_id, id));
    }
    let mut removed = 0;
    for (document_id, (_, set)) in &served {
        match wanted.get(document_id) {
            Some((_, now)) if now == set => {}
            now => removed += runs::dropped(tx, set, now.map(|(_, id)| id.as_str()))?,
        }
    }
    let snapshot = if served == wanted {
        current
    } else {
        let snapshot = new_id();
        tx.execute(
            &format!(
                "INSERT INTO snapshots (id, project_id, parent_snapshot_id, state, created_at, activated_at)
                 VALUES (?1, ?2, ?3, 'active', {NOW}, {NOW})"
            ),
            params![snapshot, job.project_id, current],
        )?;
        let mut insert = tx.prepare(
            "INSERT INTO snapshot_entries (snapshot_id, document_id, revision_id, chunk_set_id)
             VALUES (?1, ?2, ?3, ?4)",
        )?;
        for (document_id, (revision_id, set)) in &wanted {
            insert.execute(params![snapshot, document_id, revision_id, set])?;
        }
        tx.execute(
            "UPDATE snapshots SET state = 'retired' WHERE id = ?1",
            [&current],
        )?;
        tx.execute(
            "UPDATE projects SET active_snapshot_id = ?2 WHERE id = ?1",
            params![job.project_id, snapshot],
        )?;
        Some(snapshot)
    };
    runs::synced(tx, &job.id, &job.project_id, removed)?;
    tx.execute(
        &format!(
            "UPDATE jobs SET state = 'published', result_snapshot_id = ?2, updated_at = {NOW}
             WHERE id = ?1 AND state = 'validating'"
        ),
        params![job.id, snapshot],
    )?;
    deliver(tx, job)?;
    system_audit(tx, job, "index.sync.result", None, "ok")?;
    Ok("published".into())
}
