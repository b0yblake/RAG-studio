//! Keyword index of the Hub (L03-T03, K02).
//!
//! Every published revision is split into chunks with exact locators
//! ([`chunk`]); each chunk keeps its verbatim `source_text` apart from the
//! `index_text` and search keys derived from it ([`fold`]). A chunk set is
//! keyed by project, content hash, logical path and chunker version, so it
//! is built once and reused by every later snapshot and rollback with the
//! same input ([`ensure_chunk_set`]). Nothing here reads drafts: callers
//! only pass published content.

pub mod chunk;
pub mod cleanup;
pub mod fold;
pub mod runs;

use rag_store::rusqlite::{self, OptionalExtension, Transaction, params};

pub use chunk::{CHUNKER, CODE_CHUNKER, Chunk, MAX_CHUNK_BYTES, chunk_document, chunker, lf_form};

/// Deterministic id of the chunk set for this input.
pub fn chunk_set_id(project_id: &str, blob_hash: &str, path: &str) -> String {
    let key = format!("{project_id}\n{blob_hash}\n{path}\n{}", chunker(path));
    format!("cs{}", &chunk::sha256_hex(key.as_bytes())[..30])
}

fn chunk_id(set_id: &str, ordinal: usize) -> String {
    format!(
        "c{}",
        &chunk::sha256_hex(format!("{set_id}\n{ordinal}").as_bytes())[..31]
    )
}

/// Outcome of [`ensure_chunk_set`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkSet {
    pub id: String,
    pub chunk_count: usize,
    /// `false` when an existing set was reused unchanged.
    pub created: bool,
}

/// Returns the chunk set of this published content, building it (chunks
/// and search keys, in the caller's transaction) only if it does not exist.
pub fn ensure_chunk_set(
    tx: &Transaction<'_>,
    project_id: &str,
    blob_hash: &str,
    path: &str,
    markdown: bool,
    text: &str,
) -> rusqlite::Result<ChunkSet> {
    let id = chunk_set_id(project_id, blob_hash, path);
    let existing: Option<i64> = tx
        .query_row(
            "SELECT chunk_count FROM chunk_sets WHERE id = ?1",
            [&id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(count) = existing {
        return Ok(ChunkSet {
            id,
            chunk_count: usize::try_from(count).unwrap_or_default(),
            created: false,
        });
    }
    let chunks = chunk_document(text, path, markdown);
    tx.execute(
        "INSERT INTO chunk_sets (id, project_id, blob_hash, path, chunker, chunk_count, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
        params![
            id,
            project_id,
            blob_hash,
            path,
            chunker(path),
            chunks.len() as i64
        ],
    )?;
    fill(tx, &id, &chunks)?;
    Ok(ChunkSet {
        id,
        chunk_count: chunks.len(),
        created: true,
    })
}

/// Whether a stored chunk set still has every chunk and search key it was
/// built with.
pub fn chunk_set_is_whole(tx: &Transaction<'_>, set_id: &str) -> rusqlite::Result<bool> {
    let found: Option<(i64, i64)> = tx
        .query_row(
            "SELECT s.chunk_count,
                    (SELECT count(*) FROM chunks c JOIN chunks_fts f ON f.rowid = c.pk
                     WHERE c.chunk_set_id = s.id)
             FROM chunk_sets s WHERE s.id = ?1",
            [set_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(found.is_some_and(|(expected, stored)| expected == stored))
}

/// Writes the chunks and search keys of a stored set again, with the same
/// ids, from the content it was built from. Their vectors are linked again
/// by the embedding worker, without computing the same input twice.
pub fn rebuild_chunk_set(
    tx: &Transaction<'_>,
    set_id: &str,
    path: &str,
    markdown: bool,
    text: &str,
) -> rusqlite::Result<usize> {
    tx.execute("DELETE FROM chunks WHERE chunk_set_id = ?1", [set_id])?;
    let chunks = chunk_document(text, path, markdown);
    tx.execute(
        "UPDATE chunk_sets SET chunk_count = ?2 WHERE id = ?1",
        params![set_id, chunks.len() as i64],
    )?;
    fill(tx, set_id, &chunks)?;
    Ok(chunks.len())
}

fn fill(tx: &Transaction<'_>, id: &str, chunks: &[Chunk]) -> rusqlite::Result<()> {
    let mut insert = tx.prepare_cached(
        "INSERT INTO chunks (id, chunk_set_id, ordinal, line_start, line_end, byte_start, byte_end,
                             orig_start, orig_end, heading, section_path, source_text, index_text,
                             source_hash, input_hash, len_heading, len_body, len_codes)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
    )?;
    let mut keys = tx.prepare_cached(
        "INSERT INTO chunks_fts (rowid, heading, body, codes) VALUES (?1, ?2, ?3, ?4)",
    )?;
    for chunk in chunks {
        insert.execute(params![
            chunk_id(id, chunk.ordinal),
            id,
            chunk.ordinal as i64,
            chunk.line_start as i64,
            chunk.line_end as i64,
            chunk.byte_start as i64,
            chunk.byte_end as i64,
            chunk.orig_start as i64,
            chunk.orig_end as i64,
            chunk.heading,
            chunk.section_path,
            chunk.source_text,
            chunk.index_text,
            chunk.source_hash,
            chunk.input_hash,
            chunk.fts_heading.len() as i64,
            chunk.fts_body.len() as i64,
            chunk.fts_codes.len() as i64,
        ])?;
        keys.execute(params![
            tx.last_insert_rowid(),
            chunk.fts_heading.join(" "),
            chunk.fts_body.join(" "),
            chunk.fts_codes.join(" "),
        ])?;
    }
    Ok(())
}
