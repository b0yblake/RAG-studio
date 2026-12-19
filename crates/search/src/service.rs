//! Search over the caller's scope (L03-T03, PLAN 4.2 `POST P/search`).

use std::cmp::Ordering;

use rag_auth::Principal;
use rag_index::fold::{code_token, codes, fold, words};
use rag_store::rusqlite::{self, Connection, OptionalExtension, params};

use crate::evidence::Caller;
use crate::query::Query;
use crate::rank::{Fields, Stats, score};
use crate::scope::{Channel, Scope, scope};
use crate::{DEFAULT_K, MAX_EXCERPT_CHARS, MAX_K, SearchError, SearchResult};

#[derive(Debug, Clone, Copy, Default)]
pub struct SearchRequest<'a> {
    pub query: &'a str,
    /// 1–10, default 3.
    pub k: Option<usize>,
    /// `auto`, `keyword` or `hybrid`; only keyword search exists before L07.
    pub mode: Option<&'a str>,
    /// `any` or `document` (code repositories arrive in L11).
    pub kind: Option<&'a str>,
}

/// One hit: a verbatim excerpt of a chunk with its exact lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub doc_id: String,
    pub revision: String,
    pub chunk_id: String,
    pub path: String,
    /// Verified heading above the chunk, shown apart from the quote.
    pub heading: String,
    pub section_path: String,
    /// Lines of `excerpt` in the document (from 1).
    pub line_start: usize,
    pub line_end: usize,
    /// A substring of the chunk's `source_text`, at most 520 characters.
    pub excerpt: String,
    /// True when the query matched the headings or path of the chunk.
    pub heading_match: bool,
    /// Built by the Hub; opening it decides access again.
    pub source_url: String,
    /// Why this hit was added with another one (K03): `required_by` (an
    /// exception that must be read with `related_doc_id`) or
    /// `conflicts_with`. `None` for a hit found on its own.
    pub relation: Option<&'static str>,
    pub related_doc_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResponse {
    pub project_id: String,
    pub snapshot: Option<String>,
    pub mode_used: &'static str,
    /// `ok`, `no_match`, `conflict` (two visible versions of one rule in
    /// effect, both returned) or `insufficient_evidence` (the best group
    /// does not fit in `k`; `truncated` is set).
    pub status: &'static str,
    pub truncated: bool,
    pub warnings: Vec<&'static str>,
    pub hits: Vec<Hit>,
}

fn check_request(req: &SearchRequest<'_>) -> Result<(usize, Vec<&'static str>), SearchError> {
    let k = req.k.unwrap_or(DEFAULT_K);
    if !(1..=MAX_K).contains(&k) {
        return Err(SearchError::Invalid("invalid_k"));
    }
    let mut warnings = Vec::new();
    match req.mode {
        None | Some("auto" | "keyword") => {}
        Some("hybrid") => warnings.push("hybrid_unavailable"),
        Some(_) => return Err(SearchError::Invalid("invalid_mode")),
    }
    match req.kind {
        None | Some("any" | "document") => {}
        Some(_) => return Err(SearchError::Invalid("invalid_kind")),
    }
    Ok((k, warnings))
}

#[derive(Clone)]
struct Candidate {
    chunk_id: String,
    chunk_set_id: String,
    ordinal: i64,
    line_start: usize,
    heading: String,
    section_path: String,
    source_text: String,
    keys: [String; 3],
}

fn stats(conn: &Connection, sets: &str) -> rusqlite::Result<Stats> {
    conn.query_row(
        "SELECT count(*), total(len_heading), total(len_body), total(len_codes)
         FROM chunks WHERE chunk_set_id IN (SELECT value FROM json_each(?1))",
        [sets],
        |row| {
            let n: f64 = row.get::<_, i64>(0)? as f64;
            let avg = |total: f64| if n > 0.0 { total / n } else { 0.0 };
            Ok(Stats {
                chunks: n,
                avg_len: [avg(row.get(1)?), avg(row.get(2)?), avg(row.get(3)?)],
            })
        },
    )
}

fn candidates(conn: &Connection, query: &Query, sets: &str) -> rusqlite::Result<Vec<Candidate>> {
    let mut stmt = conn.prepare_cached(
        "SELECT c.id, c.chunk_set_id, c.ordinal, c.line_start, c.heading, c.section_path,
                c.source_text, chunks_fts.heading, chunks_fts.body, chunks_fts.codes
         FROM chunks_fts JOIN chunks c ON c.pk = chunks_fts.rowid
         WHERE chunks_fts MATCH ?1 AND c.chunk_set_id IN (SELECT value FROM json_each(?2))",
    )?;
    let rows = stmt.query_map(params![query.fts_expression(), sets], |row| {
        Ok(Candidate {
            chunk_id: row.get(0)?,
            chunk_set_id: row.get(1)?,
            ordinal: row.get(2)?,
            line_start: usize::try_from(row.get::<_, i64>(3)?).unwrap_or(1),
            heading: row.get(4)?,
            section_path: row.get(5)?,
            source_text: row.get(6)?,
            keys: [row.get(7)?, row.get(8)?, row.get(9)?],
        })
    })?;
    rows.collect()
}

/// Searches the caller's scope. `base_url` is the Hub's own origin, used
/// to build `source_url`; nothing from the documents becomes a link.
pub fn search(
    conn: &Connection,
    principal: &Principal,
    project_id: &str,
    channel: Channel,
    req: &SearchRequest<'_>,
    base_url: &str,
    now: &str,
) -> SearchResult<SearchResponse> {
    let caller = Caller {
        principal,
        project_id,
        channel,
        base_url,
        now,
    };
    search_paused(conn, &caller, req, &mut || {})
}

/// Attempts before giving up on a project whose snapshot keeps moving.
const ATTEMPTS: usize = 3;

/// [`search`] with `pause` run once between building the answer and the
/// final access check: tests use it to commit a revocation, withdrawal or
/// publish at that very moment. If the answer no longer holds (snapshot
/// moved, a document left the scope) the search runs again; access lost on
/// the project ends it with that error.
pub fn search_paused(
    conn: &Connection,
    caller: &Caller<'_>,
    req: &SearchRequest<'_>,
    pause: &mut dyn FnMut(),
) -> SearchResult<SearchResponse> {
    let mut pause = Some(pause);
    for _ in 0..ATTEMPTS {
        let response = match run(conn, caller, req)? {
            Ok(response) => response,
            Err(error) => return Ok(Err(error)),
        };
        if let Some(pause) = pause.take() {
            pause();
        }
        // Decide again just before answering.
        let current = match scope(
            conn,
            caller.principal,
            caller.project_id,
            caller.channel,
            caller.now,
        )? {
            Ok(scope) => scope,
            Err(error) => return Ok(Err(error)),
        };
        let holds = current.snapshot_id == response.snapshot
            && response.hits.iter().all(|hit| {
                current
                    .docs
                    .iter()
                    .any(|doc| doc.document_id == hit.doc_id && doc.revision_id == hit.revision)
            });
        if holds {
            return Ok(Ok(response));
        }
    }
    Ok(Err(SearchError::StaleSnapshot { snapshot: None }))
}

fn run(
    conn: &Connection,
    caller: &Caller<'_>,
    req: &SearchRequest<'_>,
) -> SearchResult<SearchResponse> {
    let Caller {
        principal,
        project_id,
        channel,
        base_url,
        now,
    } = *caller;
    let (k, warnings) = match check_request(req) {
        Ok(checked) => checked,
        Err(error) => return Ok(Err(error)),
    };
    let query = match Query::parse(req.query) {
        Ok(query) => query,
        Err(error) => return Ok(Err(error)),
    };
    let scope = match scope(conn, principal, project_id, channel, now)? {
        Ok(scope) => scope,
        Err(error) => return Ok(Err(error)),
    };
    let mut response = SearchResponse {
        project_id: project_id.to_owned(),
        snapshot: scope.snapshot_id.clone(),
        mode_used: "keyword",
        status: "no_match",
        truncated: false,
        warnings,
        hits: Vec::new(),
    };
    if scope.docs.is_empty() {
        return Ok(Ok(response));
    }
    let sets = scope.chunk_sets_json();
    let found = candidates(conn, &query, &sets)?;
    if found.is_empty() {
        return Ok(Ok(response));
    }
    let stats = stats(conn, &sets)?;
    let ranked = rank(&scope, &query, &stats, &found);
    let (picks, truncated) = select(conn, &scope, &ranked, k)?;
    response.hits = picks
        .into_iter()
        .filter_map(|pick| {
            let doc = scope.doc_by_set(&pick.candidate.chunk_set_id)?;
            let (excerpt, line) = excerpt(
                &pick.candidate.source_text,
                pick.candidate.line_start,
                &query,
            );
            Some(Hit {
                doc_id: doc.document_id.clone(),
                revision: doc.revision_id.clone(),
                chunk_id: pick.candidate.chunk_id.clone(),
                path: doc.path.clone(),
                heading: pick.candidate.heading.clone(),
                section_path: pick.candidate.section_path.clone(),
                line_start: line,
                line_end: line,
                excerpt,
                heading_match: pick.heading_match,
                source_url: source_url(
                    base_url,
                    project_id,
                    &doc.document_id,
                    &doc.revision_id,
                    line,
                    line,
                ),
                relation: pick.relation,
                related_doc_id: pick.related,
            })
        })
        .collect();
    response.truncated = truncated;
    if truncated {
        response.warnings.push("group_truncated");
    }
    let in_hits: Vec<&str> = response.hits.iter().map(|h| h.doc_id.as_str()).collect();
    let conflict = in_hits.iter().any(|doc| {
        scope
            .relations
            .conflicts
            .get(*doc)
            .is_some_and(|others| others.iter().any(|o| in_hits.contains(&o.as_str())))
    });
    response.status = match (response.hits.is_empty(), truncated, conflict) {
        (true, true, _) => "insufficient_evidence",
        (true, false, _) => "no_match",
        (false, _, true) => "conflict",
        (false, _, false) => "ok",
    };
    Ok(Ok(response))
}

/// A chunk chosen for the answer, with why it came along.
struct Pick {
    candidate: Candidate,
    heading_match: bool,
    relation: Option<&'static str>,
    related: Option<String>,
}

/// The best chunk of `document_id` for this query: its best ranked
/// candidate, else its first chunk (an exception need not match the
/// query to be required).
fn best_chunk(
    conn: &Connection,
    scope: &Scope,
    ranked: &[(&Candidate, bool)],
    document_id: &str,
) -> rusqlite::Result<Option<(Candidate, bool)>> {
    let Some(doc) = scope.docs.iter().find(|d| d.document_id == document_id) else {
        return Ok(None);
    };
    if let Some((candidate, heading_match)) = ranked
        .iter()
        .find(|(c, _)| c.chunk_set_id == doc.chunk_set_id)
    {
        return Ok(Some(((*candidate).clone(), *heading_match)));
    }
    conn.query_row(
        "SELECT c.id, c.chunk_set_id, c.ordinal, c.line_start, c.heading, c.section_path,
                c.source_text, f.heading, f.body, f.codes
         FROM chunks c JOIN chunks_fts f ON f.rowid = c.pk
         WHERE c.chunk_set_id = ?1 ORDER BY c.ordinal LIMIT 1",
        [&doc.chunk_set_id],
        |row| {
            Ok((
                Candidate {
                    chunk_id: row.get(0)?,
                    chunk_set_id: row.get(1)?,
                    ordinal: row.get(2)?,
                    line_start: usize::try_from(row.get::<_, i64>(3)?).unwrap_or(1),
                    heading: row.get(4)?,
                    section_path: row.get(5)?,
                    source_text: row.get(6)?,
                    keys: [row.get(7)?, row.get(8)?, row.get(9)?],
                },
                false,
            ))
        },
    )
    .optional()
}

/// Takes ranked chunks in order, each with its group (required exceptions
/// and conflicting versions not yet taken), the whole group or nothing.
/// Stops at the first group that does not fit in `k` (`truncated`): an
/// exception is never cut to keep its rule.
fn select(
    conn: &Connection,
    scope: &Scope,
    ranked: &[(&Candidate, bool)],
    k: usize,
) -> rusqlite::Result<(Vec<Pick>, bool)> {
    let mut picks: Vec<Pick> = Vec::new();
    let mut docs_in: Vec<String> = Vec::new();
    for (candidate, heading_match) in ranked {
        if picks.len() >= k {
            break;
        }
        if picks
            .iter()
            .any(|p| p.candidate.chunk_id == candidate.chunk_id)
        {
            continue;
        }
        let Some(doc) = scope.doc_by_set(&candidate.chunk_set_id) else {
            continue;
        };
        let lead = doc.document_id.clone();
        let mut group: Vec<(String, &'static str)> = Vec::new();
        for (relation, list) in [
            ("required_by", scope.relations.requires.get(&lead)),
            ("conflicts_with", scope.relations.conflicts.get(&lead)),
        ] {
            for other in list.into_iter().flatten() {
                if *other != lead
                    && !docs_in.contains(other)
                    && !group.iter().any(|(d, _)| d == other)
                {
                    group.push((other.clone(), relation));
                }
            }
        }
        let mut members = Vec::new();
        for (other, relation) in group {
            match best_chunk(conn, scope, ranked, &other)? {
                Some((chunk, matched)) => members.push(Pick {
                    candidate: chunk,
                    heading_match: matched,
                    relation: Some(relation),
                    related: Some(lead.clone()),
                }),
                // A required document without any chunk cannot be shown:
                // drop the whole group.
                None => return Ok((picks, true)),
            }
        }
        if picks.len() + 1 + members.len() > k {
            return Ok((picks, true));
        }
        picks.push(Pick {
            candidate: (*candidate).clone(),
            heading_match: *heading_match,
            relation: None,
            related: None,
        });
        docs_in.push(lead);
        for member in members {
            if let Some(doc) = scope.doc_by_set(&member.candidate.chunk_set_id) {
                docs_in.push(doc.document_id.clone());
            }
            picks.push(member);
        }
    }
    Ok((picks, false))
}

/// Scores candidates over the scope's statistics; best first, then path
/// and chunk order. Returns each candidate with whether a heading matched.
fn rank<'a>(
    scope: &Scope,
    query: &Query,
    stats: &Stats,
    found: &'a [Candidate],
) -> Vec<(&'a Candidate, bool)> {
    let mut terms: Vec<(String, [bool; 3])> = query
        .words
        .iter()
        .map(|word| (word.clone(), [true, true, false]))
        .collect();
    terms.extend(
        query
            .codes
            .iter()
            .map(|code| (code.clone(), [false, false, true])),
    );
    let fields: Vec<Fields<'_>> = found
        .iter()
        .map(|c| Fields {
            tokens: [
                c.keys[0].split_whitespace().collect(),
                c.keys[1].split_whitespace().collect(),
                c.keys[2].split_whitespace().collect(),
            ],
        })
        .collect();
    let df: Vec<f64> = terms
        .iter()
        .map(|(term, mask)| {
            fields
                .iter()
                .filter(|f| (0..3).any(|i| mask[i] && f.tokens[i].contains(&term.as_str())))
                .count() as f64
        })
        .collect();
    let mut scored: Vec<(f64, &str, i64, &Candidate, bool)> = found
        .iter()
        .zip(&fields)
        .filter_map(|(candidate, f)| {
            let path = scope.doc_by_set(&candidate.chunk_set_id)?.path.as_str();
            let heading_match = query
                .words
                .iter()
                .any(|w| f.tokens[0].contains(&w.as_str()));
            Some((
                score(stats, f, &terms, &df),
                path,
                candidate.ordinal,
                candidate,
                heading_match,
            ))
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| a.1.cmp(b.1))
            .then_with(|| a.2.cmp(&b.2))
            .then(Ordering::Equal)
    });
    scored.into_iter().map(|(_, _, _, c, h)| (c, h)).collect()
}

/// The line of `source_text` that best matches the query (most distinct
/// words, codes count double), cut to [`MAX_EXCERPT_CHARS`] around the
/// first match. Returns the excerpt (verbatim substring) and its line.
pub fn excerpt(source_text: &str, line_start: usize, query: &Query) -> (String, usize) {
    // (matches, line index): the first non-blank line with the most matches.
    let mut best: Option<(usize, usize)> = None;
    for (index, line) in source_text.split('\n').enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let line_words = words(line);
        let line_codes: Vec<String> = codes(line).iter().map(|c| code_token(c)).collect();
        let hits = query
            .words
            .iter()
            .filter(|w| line_words.contains(w))
            .count()
            + 2 * query
                .codes
                .iter()
                .filter(|c| line_codes.contains(c))
                .count();
        if best.is_none_or(|(most, _)| hits > most) {
            best = Some((hits, index));
        }
    }
    let index = best.map_or(0, |(_, index)| index);
    let line = source_text
        .split('\n')
        .nth(index)
        .unwrap_or_default()
        .trim();
    (window(line, query), line_start + index)
}

/// At most [`MAX_EXCERPT_CHARS`] characters of `line`, starting a little
/// before the first word that matches the query.
fn window(line: &str, query: &Query) -> String {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    if chars.len() <= MAX_EXCERPT_CHARS {
        return line.to_owned();
    }
    let mut first = 0;
    let mut i = 0;
    while i < chars.len() {
        if chars[i].1.is_alphanumeric() {
            let start = i;
            while i < chars.len() && chars[i].1.is_alphanumeric() {
                i += 1;
            }
            let byte_end = chars.get(i).map_or(line.len(), |c| c.0);
            if query.words.contains(&fold(&line[chars[start].0..byte_end])) {
                first = start;
                break;
            }
        } else {
            i += 1;
        }
    }
    let begin = first
        .saturating_sub(80)
        .min(chars.len() - MAX_EXCERPT_CHARS);
    let end = begin + MAX_EXCERPT_CHARS;
    let byte_begin = chars[begin].0;
    let byte_end = chars.get(end).map_or(line.len(), |c| c.0);
    line[byte_begin..byte_end].to_owned()
}

/// Hub URL of the exact revision source, with the lines as a fragment.
pub fn source_url(
    base_url: &str,
    project_id: &str,
    document_id: &str,
    revision_id: &str,
    line_start: usize,
    line_end: usize,
) -> String {
    format!(
        "{}/api/v1/projects/{project_id}/documents/{document_id}/revisions/{revision_id}/source#L{line_start}-L{line_end}",
        base_url.trim_end_matches('/')
    )
}
