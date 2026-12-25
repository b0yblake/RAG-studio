//! Document embedding jobs (L07-T02).
//!
//! The work is whatever the database says is missing: chunks of every
//! project's active snapshot that have no vector yet under the active model.
//! A second wake-up, a restart or a duplicate trigger therefore finds the
//! same (or less) work and never embeds a chunk twice.
//!
//! One [`step`] handles one batch in three phases:
//!
//! 1. read (fresh read-only connection): up to `limit` missing chunks, and
//!    which of their reuse keys already have a vector in the same project;
//! 2. embed only the inputs that have no vector, with **no transaction
//!    open** (inference can take seconds); a failure is counted on the
//!    index runs of the batch's chunks and the batch is tried again;
//! 3. write, in one short transaction: if the model is no longer active
//!    the batch is dropped; vectors are stored only for projects that still
//!    exist, links only for chunks that still exist.
//!
//! The reuse key ([`job_key`]) covers the model fingerprint (model and
//! tokenizer files, prefixes, pooling, normalisation, dimensions, token
//! limit), the chunker and the exact input (passage prefix, NFC of the
//! chunk's index text: path, section path and text). Revision numbers,
//! permissions and channels are not part of the input, so changing them
//! makes no new vector; renaming a section changes the input of the chunks
//! under it and only those.

use std::collections::{BTreeMap, HashSet};

use rag_index::runs;
use rag_store::Store;
use rag_store::rusqlite::{Connection, OptionalExtension, params};

use crate::ModelError;
use crate::engine::Embedder;
use crate::manifest::sha256_hex;
use crate::registry;
use crate::vector::encode;

/// Reuse key of a document vector.
pub fn job_key(fingerprint: &str, chunker: &str, input: &str) -> String {
    sha256_hex(format!("{fingerprint}\n{chunker}\n{input}").as_bytes())
}

/// A chunk of an active snapshot without a vector under the model.
#[derive(Debug, Clone)]
struct Work {
    chunk_pk: i64,
    chunk_set_id: String,
    project_id: String,
    chunker: String,
    index_text: String,
}

/// What one step did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StepReport {
    /// Chunks linked to a vector.
    pub chunks: usize,
    /// Inputs sent to the model (document embeddings computed).
    pub embedded: usize,
    /// Chunks that share a vector: it already existed in their project, or
    /// another chunk of the batch has the same input.
    pub reused: usize,
    /// Inputs longer than the model's token limit (their end was cut).
    pub truncated: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Nothing missing for this model.
    Idle,
    /// A batch was embedded and stored.
    Done(StepReport),
    /// The model stopped being active while the batch ran: nothing stored.
    Dropped,
}

/// Chunks of active snapshots without a vector under `model_id`, in a
/// stable order (project, then chunk).
fn missing(conn: &Connection, model_id: &str, limit: usize) -> Result<Vec<Work>, ModelError> {
    let mut stmt = conn.prepare(
        "SELECT c.pk, cs.id, cs.project_id, cs.chunker, c.index_text
         FROM projects p
         JOIN snapshot_entries se ON se.snapshot_id = p.active_snapshot_id
         JOIN chunk_sets cs ON cs.id = se.chunk_set_id
         JOIN chunks c ON c.chunk_set_id = cs.id
         WHERE NOT EXISTS (
             SELECT 1 FROM chunk_embeddings ce WHERE ce.chunk_pk = c.pk AND ce.model_id = ?1
         )
         ORDER BY cs.project_id, c.pk
         LIMIT ?2",
    )?;
    let rows = stmt
        .query_map(
            params![model_id, i64::try_from(limit).unwrap_or(i64::MAX)],
            |r| {
                Ok(Work {
                    chunk_pk: r.get(0)?,
                    chunk_set_id: r.get(1)?,
                    project_id: r.get(2)?,
                    chunker: r.get(3)?,
                    index_text: r.get(4)?,
                })
            },
        )?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// How many chunks of active snapshots still lack a vector under the model.
pub fn pending(conn: &Connection, model_id: &str) -> Result<u64, ModelError> {
    let count: i64 = conn.query_row(
        "SELECT count(*)
         FROM projects p
         JOIN snapshot_entries se ON se.snapshot_id = p.active_snapshot_id
         JOIN chunks c ON c.chunk_set_id = se.chunk_set_id
         WHERE NOT EXISTS (
             SELECT 1 FROM chunk_embeddings ce WHERE ce.chunk_pk = c.pk AND ce.model_id = ?1
         )",
        [model_id],
        |r| r.get(0),
    )?;
    Ok(u64::try_from(count).unwrap_or(0))
}

/// Embeds one batch of missing chunks for the embedder's model.
pub fn step(store: &Store, embedder: &dyn Embedder, limit: usize) -> Result<Step, ModelError> {
    let model_id = embedder.model_id().to_owned();
    let fingerprint = embedder.fingerprint().to_owned();

    // 1. Read the work and the vectors that already exist.
    let (work, known) = {
        let model_id = model_id.clone();
        let fingerprint = fingerprint.clone();
        registry::read(store, move |conn| {
            let work = missing(conn, &model_id, limit)?;
            let mut known = HashSet::new();
            let mut exists = conn.prepare(
                "SELECT 1 FROM embeddings WHERE project_id = ?1 AND model_id = ?2 AND input_key = ?3",
            )?;
            for item in &work {
                let key = job_key(&fingerprint, &item.chunker, &embedder_input(item));
                if exists
                    .query_row(params![item.project_id, model_id, key], |_| Ok(()))
                    .optional()?
                    .is_some()
                {
                    known.insert((item.project_id.clone(), key));
                }
            }
            Ok((work, known))
        })?
    };
    if work.is_empty() {
        return Ok(Step::Idle);
    }

    // 2. Embed what is missing, once per distinct input, outside any
    //    transaction.
    let mut links = Vec::with_capacity(work.len());
    // (project, chunk set) -> (vectors created, vectors reused)
    let mut per_set: BTreeMap<(String, String), (i64, i64)> = BTreeMap::new();
    let mut to_embed: BTreeMap<String, String> = BTreeMap::new(); // key -> model input
    let mut report = StepReport::default();
    for item in &work {
        let input = embedder.passage_input(&item.index_text);
        let key = job_key(&fingerprint, &item.chunker, &embedder_input(item));
        let counts = per_set
            .entry((item.project_id.clone(), item.chunk_set_id.clone()))
            .or_default();
        if known.contains(&(item.project_id.clone(), key.clone())) || to_embed.contains_key(&key) {
            report.reused += 1;
            counts.1 += 1;
        } else {
            to_embed.insert(key.clone(), input);
            counts.0 += 1;
        }
        links.push((item.chunk_pk, item.project_id.clone(), key));
    }
    let keys: Vec<String> = to_embed.keys().cloned().collect();
    let inputs: Vec<String> = to_embed.into_values().collect();
    let vectors = match embedder.embed_inputs(&inputs) {
        Ok(vectors) => vectors,
        Err(error) => {
            let code = error.code();
            registry::change(store, move |tx| {
                for (project_id, set_id) in per_set.keys() {
                    runs::vector_failure(tx, project_id, set_id, code)?;
                }
                Ok(())
            })?;
            return Err(error);
        }
    };
    report.embedded = vectors.len();
    report.truncated = vectors.iter().filter(|v| v.truncated).count();
    let computed: BTreeMap<String, crate::engine::Embedded> =
        keys.into_iter().zip(vectors).collect();
    let dims = embedder.dimensions();

    // 3. Store, unless the model was retired or replaced meanwhile.
    let stored = registry::change(store, move |tx| {
        let active: Option<String> = tx
            .query_row(
                "SELECT id FROM embedding_models WHERE state = 'active'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if active.as_deref() != Some(model_id.as_str()) {
            return Ok(None);
        }
        let mut insert_vector = tx.prepare(
            "INSERT OR IGNORE INTO embeddings
                 (project_id, model_id, input_key, dims, vector, tokens, truncated, created_at)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE EXISTS (SELECT 1 FROM projects WHERE id = ?1)",
        )?;
        let mut insert_link = tx.prepare(
            "INSERT OR IGNORE INTO chunk_embeddings (chunk_pk, model_id, project_id, input_key)
             SELECT ?1, ?2, ?3, ?4
             WHERE EXISTS (SELECT 1 FROM chunks WHERE pk = ?1)
               AND EXISTS (SELECT 1 FROM embeddings
                           WHERE project_id = ?3 AND model_id = ?2 AND input_key = ?4)",
        )?;
        let mut linked = 0;
        for (chunk_pk, project_id, key) in &links {
            if let Some(embedded) = computed.get(key) {
                insert_vector.execute(params![
                    project_id,
                    model_id,
                    key,
                    i64::try_from(dims).unwrap_or(0),
                    encode(&embedded.vector),
                    i64::try_from(embedded.tokens).unwrap_or(i64::MAX),
                    i64::from(embedded.truncated),
                ])?;
            }
            linked += insert_link.execute(params![chunk_pk, model_id, project_id, key])?;
        }
        for ((project_id, set_id), (created, reused)) in &per_set {
            runs::add_vectors(tx, project_id, set_id, *created, *reused)?;
        }
        Ok(Some(linked))
    })?;
    match stored {
        None => Ok(Step::Dropped),
        Some(linked) => {
            report.chunks = linked;
            Ok(Step::Done(report))
        }
    }
}

/// The normalised input of a chunk as the reuse key sees it. The passage
/// prefix is part of the fingerprint, so the key needs only the text.
fn embedder_input(item: &Work) -> String {
    use unicode_normalization::UnicodeNormalization;
    item.index_text.nfc().collect()
}
