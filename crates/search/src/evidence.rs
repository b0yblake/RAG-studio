//! Opening one cited chunk, and the index status, over the caller's scope
//! (L03-T05; PLAN 4.2–4.3; K04).
//!
//! Every call decides access first ([`scope`]), then where the chunk
//! stands. A chunk of a document the caller cannot read now (forbidden,
//! withdrawn, out of effect, another project, never existed) is one and
//! the same `not found`. Only when the caller may read the document does an
//! older snapshot report `stale_snapshot` (search again). Just before the
//! answer leaves, access is decided once more, so a revocation or
//! withdrawal committed while the read was in progress still stops it.

use rag_auth::{AuthError, Principal};
use rag_index::{CHUNKER, CODE_CHUNKER};
use rag_store::rusqlite::{self, Connection, OptionalExtension, params};

use crate::cursor::{self, Binding, CURSOR_TTL_SECONDS, CursorError, CursorKey, MAX_CURSOR_CHARS};
use crate::excerpt::{short_heading, short_section};
use crate::scope::{self, Channel, GitMark, Scope, VisibleDoc, json_array};
use crate::service::{ModelState, missing_vectors, source_url};
use crate::{SearchError, SearchResult};

/// Largest window of one chunk in UTF-8 bytes (PLAN 4.3).
pub const MAX_WINDOW_BYTES: usize = 16 * 1024;
/// Smallest window: room for any one character.
pub const MIN_WINDOW_BYTES: usize = 4;
/// Version of the retrieval contract shared by REST and MCP.
pub const CONTRACT: &str = "rag-studio/retrieval@1";
/// What this Hub's retrieval contract supports, for clients to check.
pub const CAPABILITIES: &[&str] = &[
    "search.groups",
    "search.conflict",
    "search.partial",
    "get_chunk.cursor",
    "stale_snapshot",
];
const MAX_ID_CHARS: usize = 64;

/// Who reads, where, for which channel, at what time (UTC
/// `YYYY-MM-DDTHH:MM:SSZ`), and the Hub origin used to build links.
#[derive(Debug, Clone, Copy)]
pub struct Caller<'a> {
    pub principal: &'a Principal,
    pub project_id: &'a str,
    pub channel: Channel,
    pub base_url: &'a str,
    pub now: &'a str,
}

#[derive(Debug, Clone, Copy)]
pub struct ChunkRequest<'a> {
    pub chunk_id: &'a str,
    /// The snapshot of the search that returned the chunk.
    pub snapshot: &'a str,
    /// `next_cursor` of the previous window, to read on.
    pub cursor: Option<&'a str>,
}

/// One window of a chunk: verbatim text with its exact lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkWindow {
    pub project_id: String,
    pub snapshot: String,
    pub doc_id: String,
    pub revision: String,
    pub chunk_id: String,
    pub path: String,
    pub git: Option<GitMark>,
    pub heading: String,
    pub section_path: String,
    /// Lines of `text` in the document (from 1).
    pub line_start: usize,
    pub line_end: usize,
    /// Byte offset of `text` in the chunk, and the chunk's length.
    pub offset: usize,
    pub chunk_bytes: usize,
    pub text: String,
    /// Set when the chunk goes on after this window.
    pub next_cursor: Option<String>,
    pub source_url: String,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_CHARS
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn hidden() -> SearchError {
    SearchError::Auth(AuthError::NotFound)
}

fn stale(scope: &Scope) -> SearchError {
    SearchError::StaleSnapshot {
        snapshot: scope.snapshot_id.clone(),
    }
}

/// Unix seconds of a UTC time string, read by SQLite.
pub(crate) fn seconds(conn: &Connection, utc: &str) -> rusqlite::Result<Option<i64>> {
    conn.query_row("SELECT CAST(strftime('%s', ?1) AS INTEGER)", [utc], |row| {
        row.get(0)
    })
}

struct Stored {
    chunk_set_id: String,
    project_id: String,
    line_start: usize,
    heading: String,
    section_path: String,
    source_text: String,
}

fn stored_chunk(conn: &Connection, chunk_id: &str) -> rusqlite::Result<Option<Stored>> {
    conn.query_row(
        "SELECT c.chunk_set_id, s.project_id, c.line_start, c.heading, c.section_path,
                c.source_text
         FROM chunks c JOIN chunk_sets s ON s.id = c.chunk_set_id WHERE c.id = ?1",
        [chunk_id],
        |row| {
            Ok(Stored {
                chunk_set_id: row.get(0)?,
                project_id: row.get(1)?,
                line_start: usize::try_from(row.get::<_, i64>(2)?).unwrap_or(1),
                heading: row.get(3)?,
                section_path: row.get(4)?,
                source_text: row.get(5)?,
            })
        },
    )
    .optional()
}

enum Placement {
    Serve(VisibleDoc),
    Stale,
    Hidden,
}

/// Where the chunk stands for this scope and the snapshot the caller names:
/// hidden unless a document the caller may read now serves or served it;
/// stale when that document is readable but the snapshot moved on; hidden
/// again when the snapshot is current but does not serve this chunk.
fn place(
    conn: &Connection,
    scope: &Scope,
    stored: &Stored,
    snapshot: &str,
) -> rusqlite::Result<Placement> {
    if stored.project_id != scope.project_id {
        return Ok(Placement::Hidden);
    }
    let mut stmt = conn.prepare_cached(
        "SELECT DISTINCT document_id FROM snapshot_entries WHERE chunk_set_id = ?1",
    )?;
    let served: Vec<String> = stmt
        .query_map([&stored.chunk_set_id], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let Some(doc) = scope
        .docs
        .iter()
        .find(|doc| served.contains(&doc.document_id))
    else {
        return Ok(Placement::Hidden);
    };
    if scope.snapshot_id.as_deref() != Some(snapshot) {
        return Ok(Placement::Stale);
    }
    if doc.chunk_set_id != stored.chunk_set_id {
        return Ok(Placement::Hidden);
    }
    Ok(Placement::Serve(doc.clone()))
}

/// End of the window that starts at `offset`: at most `max` bytes, never
/// inside a UTF-8 character, and just after the last line break inside the
/// window when there is one.
pub(crate) fn window_end(text: &str, offset: usize, max: usize) -> usize {
    let limit = offset.saturating_add(max);
    if limit >= text.len() {
        return text.len();
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    if let Some(newline) = text[offset..end].rfind('\n') {
        return offset + newline + 1;
    }
    if end == offset {
        end = offset + text[offset..].chars().next().map_or(1, char::len_utf8);
    }
    end
}

/// Opens one window (at most [`MAX_WINDOW_BYTES`]) of a chunk returned by a
/// search of `req.snapshot`.
pub fn get_chunk(
    conn: &Connection,
    caller: &Caller<'_>,
    req: &ChunkRequest<'_>,
    key: &CursorKey,
) -> SearchResult<ChunkWindow> {
    get_chunk_with(conn, caller, req, key, MAX_WINDOW_BYTES, &mut || {})
}

/// [`get_chunk`] with a window of `window_bytes` (clamped to
/// [`MIN_WINDOW_BYTES`]..=[`MAX_WINDOW_BYTES`]) and `pause` run once
/// between building the answer and the final access check: tests use it to
/// commit a revocation, withdrawal or publish at that very moment.
pub fn get_chunk_with(
    conn: &Connection,
    caller: &Caller<'_>,
    req: &ChunkRequest<'_>,
    key: &CursorKey,
    window_bytes: usize,
    pause: &mut dyn FnMut(),
) -> SearchResult<ChunkWindow> {
    if !valid_id(req.chunk_id) {
        return Ok(Err(SearchError::Invalid("invalid_chunk_id")));
    }
    if !valid_id(req.snapshot) {
        return Ok(Err(SearchError::Invalid("invalid_snapshot")));
    }
    if req
        .cursor
        .is_some_and(|c| c.is_empty() || c.len() > MAX_CURSOR_CHARS)
    {
        return Ok(Err(SearchError::Invalid("invalid_cursor")));
    }
    let window_bytes = window_bytes.clamp(MIN_WINDOW_BYTES, MAX_WINDOW_BYTES);
    let scope = match scope::scope(
        conn,
        caller.principal,
        caller.project_id,
        caller.channel,
        caller.now,
    )? {
        Ok(scope) => scope,
        Err(error) => return Ok(Err(error)),
    };
    let Some(stored) = stored_chunk(conn, req.chunk_id)? else {
        return Ok(Err(hidden()));
    };
    let doc = match place(conn, &scope, &stored, req.snapshot)? {
        Placement::Serve(doc) => doc,
        Placement::Stale => return Ok(Err(stale(&scope))),
        Placement::Hidden => return Ok(Err(hidden())),
    };
    let Some(now) = seconds(conn, caller.now)? else {
        return Ok(Err(SearchError::Invalid("invalid_clock")));
    };
    let binding = Binding {
        project_id: caller.project_id,
        user_id: &caller.principal.user_id,
        channel: caller.channel.as_str(),
        snapshot: req.snapshot,
        revision: &doc.revision_id,
        chunk_id: req.chunk_id,
    };
    let text = &stored.source_text;
    let offset = match req.cursor.map(|c| cursor::open(key, &binding, c, now)) {
        None => 0,
        Some(Ok(offset)) if offset < text.len() && text.is_char_boundary(offset) => offset,
        Some(Ok(_) | Err(CursorError::Invalid)) => {
            return Ok(Err(SearchError::Invalid("invalid_cursor")));
        }
        Some(Err(CursorError::Expired)) => {
            return Ok(Err(SearchError::Invalid("cursor_expired")));
        }
    };
    let end = window_end(text, offset, window_bytes);
    let window = &text[offset..end];
    let line_start = stored.line_start + text[..offset].matches('\n').count();
    let line_end = line_start + window.trim_end_matches('\n').matches('\n').count();

    pause();
    // Decide again just before answering.
    let current = match scope::scope(
        conn,
        caller.principal,
        caller.project_id,
        caller.channel,
        caller.now,
    )? {
        Ok(scope) => scope,
        Err(error) => return Ok(Err(error)),
    };
    match place(conn, &current, &stored, req.snapshot)? {
        Placement::Serve(now_doc) if now_doc.revision_id == doc.revision_id => {}
        Placement::Stale => return Ok(Err(stale(&current))),
        Placement::Serve(_) | Placement::Hidden => return Ok(Err(hidden())),
    }

    let next_cursor =
        (end < text.len()).then(|| cursor::issue(key, &binding, end, now + CURSOR_TTL_SECONDS));
    Ok(Ok(ChunkWindow {
        project_id: caller.project_id.to_owned(),
        snapshot: req.snapshot.to_owned(),
        source_url: source_url(
            caller.base_url,
            caller.project_id,
            &doc.document_id,
            &doc.revision_id,
            line_start,
            line_end,
        ),
        doc_id: doc.document_id,
        revision: doc.revision_id,
        chunk_id: req.chunk_id.to_owned(),
        path: doc.path,
        git: doc.git,
        heading: short_heading(&stored.heading),
        section_path: short_section(&stored.section_path),
        line_start,
        line_end,
        offset,
        chunk_bytes: text.len(),
        text: window.to_owned(),
        next_cursor,
    }))
}

/// What the index serves the caller now. Counts cover only the caller's
/// scope; no queue lengths, errors or other operational figures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexStatus {
    pub project_id: String,
    pub snapshot: Option<String>,
    /// When the snapshot became active.
    pub activated_at: Option<String>,
    /// No publish of a document in scope is still in progress.
    pub fresh: bool,
    /// Documents and chunks in the caller's scope.
    pub documents: usize,
    pub chunks: usize,
    /// Search modes available now.
    pub modes: Vec<&'static str>,
    /// Embedding model in use (none before L07).
    pub embedding: Option<String>,
    pub chunker: &'static str,
    /// Set when some of the documents are source code.
    pub code_chunker: Option<&'static str>,
    pub contract: &'static str,
    pub capabilities: Vec<&'static str>,
    pub warnings: Vec<&'static str>,
}

pub fn status(conn: &Connection, caller: &Caller<'_>) -> SearchResult<IndexStatus> {
    status_with(conn, caller, ModelState::Off)
}

/// [`status`] with the Hub's embedding model: `hybrid` is listed only when
/// the model is loaded and every chunk in the caller's scope has its
/// vector, the same condition under which a search runs hybrid.
pub fn status_with(
    conn: &Connection,
    caller: &Caller<'_>,
    model: ModelState<'_>,
) -> SearchResult<IndexStatus> {
    let scope = match scope::scope(
        conn,
        caller.principal,
        caller.project_id,
        caller.channel,
        caller.now,
    )? {
        Ok(scope) => scope,
        Err(error) => return Ok(Err(error)),
    };
    let activated_at: Option<String> = match &scope.snapshot_id {
        Some(snapshot) => conn
            .query_row(
                "SELECT activated_at FROM snapshots WHERE id = ?1",
                [snapshot],
                |row| row.get(0),
            )
            .optional()?
            .flatten(),
        None => None,
    };
    let docs = json_array(scope.docs.iter().map(|doc| doc.document_id.as_str()));
    let pending: i64 = conn.query_row(
        "SELECT count(*) FROM jobs
         WHERE project_id = ?1 AND state IN ('queued', 'indexing', 'validating')
           AND document_id IN (SELECT value FROM json_each(?2))",
        params![caller.project_id, docs],
        |row| row.get(0),
    )?;
    let chunks: i64 = conn.query_row(
        "SELECT count(*) FROM chunks WHERE chunk_set_id IN (SELECT value FROM json_each(?1))",
        [scope.chunk_sets_json()],
        |row| row.get(0),
    )?;
    let mut warnings = Vec::new();
    if scope.snapshot_id.is_none() {
        warnings.push("no_snapshot");
    }
    if pending > 0 {
        warnings.push("publish_pending");
    }
    let mut modes = vec!["keyword"];
    let embedding = match model {
        ModelState::Off => None,
        ModelState::Unavailable(why) => {
            warnings.push(why);
            None
        }
        ModelState::Ready(model_id) => {
            if missing_vectors(conn, &scope.chunk_sets_json(), model_id)? > 0 {
                warnings.push("embedding_pending");
            } else {
                modes.push("hybrid");
            }
            Some(model_id.to_owned())
        }
    };
    Ok(Ok(IndexStatus {
        project_id: caller.project_id.to_owned(),
        snapshot: scope.snapshot_id.clone(),
        activated_at,
        fresh: pending == 0,
        documents: scope.docs.len(),
        chunks: usize::try_from(chunks).unwrap_or(0),
        modes,
        embedding,
        chunker: CHUNKER,
        code_chunker: scope
            .docs
            .iter()
            .any(|doc| rag_index::chunker(&doc.path) == CODE_CHUNKER)
            .then_some(CODE_CHUNKER),
        contract: CONTRACT,
        capabilities: CAPABILITIES.to_vec(),
        warnings,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads `text` window by window and checks nothing is lost or repeated.
    fn read_all(text: &str, max: usize) -> Vec<&str> {
        let mut out = Vec::new();
        let mut offset = 0;
        while offset < text.len() {
            let end = window_end(text, offset, max);
            assert!(end > offset, "progress at {offset}");
            assert!(end - offset <= max.max(4), "window too large");
            out.push(&text[offset..end]);
            offset = end;
        }
        out
    }

    #[test]
    fn windows_cover_the_text_exactly_without_splitting_a_character() {
        let long_line: String = "ađ€😀".repeat(60);
        let text = format!("một\nhai dòng\n{long_line}\nbốn\n");
        for max in [4, 5, 7, 16, 33, 100, 1000] {
            let parts = read_all(&text, max);
            assert_eq!(parts.concat(), text, "max {max}");
        }
        // A window ends after the last line break inside it; a long line
        // is cut at a character boundary.
        let parts = read_all(&text, 16);
        assert_eq!(parts[0], "một\nhai dòng\n");
        assert_eq!(parts[1], "ađ€😀ađ€");
    }
}
