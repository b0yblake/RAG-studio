//! Removes index data nothing can read any more (L08-T01).
//!
//! Reading never waits for this: every request decides access, document
//! state and snapshot first, so a withdrawn or superseded text is out of
//! reach before its rows are gone. Kept are the active snapshot, the
//! snapshots replaced less than [`KEEP_REPLACED_HOURS`] ago (a chunk of one
//! then still answers "stale, search again"), and everything of a project
//! while one of its jobs is running. Published revisions and their bytes
//! are history, not index: they stay.
//!
//! One [`step`] is one short transaction; the Hub repeats it until nothing
//! is left.

use rag_store::rusqlite::{self, Transaction, params};

/// How long a replaced snapshot keeps its list of documents.
pub const KEEP_REPLACED_HOURS: u32 = 24;
/// Chunk sets (documents' chunks) removed per step.
pub const SETS_PER_STEP: usize = 20;
/// Snapshots emptied and vectors removed per step.
const ROWS_PER_STEP: i64 = 500;

/// What one step removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cleaned {
    /// Snapshot entries: which document a replaced snapshot served.
    pub entries: usize,
    pub chunk_sets: usize,
    pub vectors: usize,
}

impl Cleaned {
    pub fn is_empty(self) -> bool {
        self == Self::default()
    }

    pub fn add(&mut self, other: Self) {
        self.entries += other.entries;
        self.chunk_sets += other.chunk_sets;
        self.vectors += other.vectors;
    }
}

const NO_PENDING_JOB: &str = "NOT EXISTS (SELECT 1 FROM jobs j WHERE j.project_id = p.id
         AND j.state IN ('queued', 'indexing', 'validating'))";

pub fn step(tx: &Transaction<'_>, keep_hours: u32) -> rusqlite::Result<Cleaned> {
    // 1. Replaced snapshots stop listing documents: old ones all of them,
    //    recent ones those withdrawn since (nobody may read these, so none
    //    is owed a "stale" answer).
    let entries = tx.execute(
        &format!(
            "DELETE FROM snapshot_entries WHERE (snapshot_id, document_id) IN (
                 SELECT e.snapshot_id, e.document_id
                 FROM projects p
                 JOIN snapshots s ON s.project_id = p.id AND s.id IS NOT p.active_snapshot_id
                 JOIN snapshot_entries e ON e.snapshot_id = s.id
                 JOIN documents d ON d.id = e.document_id
                 WHERE {NO_PENDING_JOB}
                   AND (d.state = 'withdrawn' OR EXISTS (
                        SELECT 1 FROM snapshots n WHERE n.parent_snapshot_id = s.id
                          AND julianday(n.activated_at) <= julianday('now') - ?1 / 24.0))
                 LIMIT ?2)"
        ),
        params![keep_hours, ROWS_PER_STEP],
    )?;

    // 2. Chunk sets no snapshot lists. Their chunks, search keys and vector
    //    links go with them; finished jobs forget the set they built.
    let sets: Vec<String> = {
        let mut stmt = tx.prepare(&format!(
            "SELECT cs.id FROM chunk_sets cs JOIN projects p ON p.id = cs.project_id
             WHERE NOT EXISTS (SELECT 1 FROM snapshot_entries e WHERE e.chunk_set_id = cs.id)
               AND {NO_PENDING_JOB}
             LIMIT ?1"
        ))?;
        stmt.query_map([i64::try_from(SETS_PER_STEP).unwrap_or(1)], |row| {
            row.get(0)
        })?
        .collect::<Result<_, _>>()?
    };
    for set in &sets {
        tx.execute(
            "UPDATE jobs SET chunk_set_id = NULL WHERE chunk_set_id = ?1",
            [set],
        )?;
        tx.execute("DELETE FROM chunk_sets WHERE id = ?1", [set])?;
    }

    // 3. Vectors no chunk uses. The embedding worker stores a vector and
    //    its link in one transaction, and computes again one that it saw
    //    before this step removed it.
    let vectors = tx.execute(
        "DELETE FROM embeddings WHERE (project_id, model_id, input_key) IN (
             SELECT e.project_id, e.model_id, e.input_key FROM embeddings e
             WHERE NOT EXISTS (SELECT 1 FROM chunk_embeddings ce
                               WHERE ce.project_id = e.project_id AND ce.model_id = e.model_id
                                 AND ce.input_key = e.input_key)
             LIMIT ?1)",
        [ROWS_PER_STEP],
    )?;
    Ok(Cleaned {
        entries,
        chunk_sets: sets.len(),
        vectors,
    })
}
