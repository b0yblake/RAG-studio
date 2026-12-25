//! Search over the caller's scope (L03-T03, PLAN 4.2 `POST P/search`).

use std::cmp::Ordering;

use rag_auth::Principal;
use rag_index::fold::{code_token, codes, fold, names_item, words};
use rag_store::rusqlite::{self, Connection, OptionalExtension, params};

use crate::evidence::Caller;
use crate::query::Query;
use crate::rank::{Fields, Stats, idf, score};
use crate::scope::{Channel, Scope, scope};
use crate::{DEFAULT_K, MAX_EXCERPT_CHARS, MAX_K, SearchError, SearchResult};

#[derive(Debug, Clone, Copy, Default)]
pub struct SearchRequest<'a> {
    pub query: &'a str,
    /// 1–10, default 3.
    pub k: Option<usize>,
    /// `auto` (default), `keyword` or `hybrid`; `vector` only with
    /// [`Self::eval_modes`].
    pub mode: Option<&'a str>,
    /// `any` or `document` (code repositories arrive in L11).
    pub kind: Option<&'a str>,
    /// What the Hub could do with the active embedding model for this query.
    pub vectors: Vectors<'a>,
    /// Accepts `mode = vector` (the vector branch alone), for the L07-T04
    /// baseline. The Hub never sets it: its API knows three modes.
    pub eval_modes: bool,
    /// Another keyword floor than [`MIN_COVERAGE`], to calibrate it; only
    /// with [`Self::eval_modes`].
    pub min_coverage: Option<f64>,
    /// What the Hub can do to rerank hybrid candidates.
    pub reranking: Reranking<'a>,
}

/// The reranker side of a hybrid search, decided by the Hub before the
/// call. Without scores the fused order and the floors of the two branches
/// stand, so a search never fails because of the reranker.
#[derive(Debug, Clone, Copy, Default)]
pub enum Reranking<'a> {
    /// No reranker is published: nothing to warn about.
    #[default]
    Off,
    /// One is published but cannot score now: the warning to give.
    Unavailable(&'static str),
    Ready(Rerank<'a>),
}

/// Scores a question against passages, one score each in the order given;
/// the last ones may be missing for lack of time ([`RERANK_ENOUGH`]). Or
/// the warning to give when there are none (too slow, busy, failed).
pub type ScorePassages<'a> = dyn Fn(&str, Vec<String>) -> Result<Vec<f32>, &'static str> + 'a;

/// The first [`RERANK_CANDIDATES`] fused candidates, all of the caller's
/// scope, are scored against the question and reordered. The score then
/// decides what is evidence, so both branches come without their floors.
/// No statement is open while `scores` runs: a slow model holds no lock
/// and no read transaction.
#[derive(Clone, Copy)]
pub struct Rerank<'a> {
    pub scores: &'a ScorePassages<'a>,
    /// The best candidate must reach it, or the question has no evidence.
    pub min_best: f32,
    /// Every other candidate must reach it to be kept.
    pub min_each: f32,
}

impl std::fmt::Debug for Rerank<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rerank")
            .field("min_best", &self.min_best)
            .field("min_each", &self.min_each)
            .finish_non_exhaustive()
    }
}

/// The query embedded by the Hub with the active model.
#[derive(Debug, Clone, Copy)]
pub struct QueryVector<'a> {
    pub model_id: &'a str,
    /// Unit length, the model's dimensions.
    pub values: &'a [f32],
    /// Cosine under which a chunk is not a vector candidate: calibrated per
    /// model on the dev set (L07-T04), so that a question without evidence
    /// is not answered with "the nearest" chunk.
    pub min_similarity: f32,
}

/// The embedding side of a search, decided by the Hub before the call.
#[derive(Debug, Clone, Copy, Default)]
pub enum Vectors<'a> {
    /// No model is published: keyword search, nothing to warn about.
    #[default]
    Off,
    /// A model is published but cannot embed now (loading, failed to load,
    /// the query embedding failed): the warning to give.
    Unavailable(&'static str),
    Ready(QueryVector<'a>),
}

/// The model side of `GET P/status`.
#[derive(Debug, Clone, Copy, Default)]
pub enum ModelState<'a> {
    #[default]
    Off,
    Unavailable(&'static str),
    /// The active model, loaded.
    Ready(&'a str),
}

/// Candidates kept from each branch before fusion (PLAN L07-T03).
pub const BRANCH_CANDIDATES: usize = 30;
/// The RRF constant: a chunk scores `1 / (RRF_K + rank)` in each branch.
pub const RRF_K: f64 = 60.0;
/// Most candidates a reranker reads. PLAN L13-T03 allows 15; ten long
/// passages are what a laptop CPU scores within the time a search has, and
/// they keep K05 on the dev set (ADR 0010).
pub const RERANK_CANDIDATES: usize = 10;
/// Scores of so many candidates decide a question when there was no time
/// for the rest: fewer lose K05 on the dev set.
pub const RERANK_ENOUGH: usize = 8;
/// Some candidates were left out for lack of time.
const RERANK_PARTIAL: &str = "rerank_partial";
/// The reranker answered with too few scores, too many or no numbers.
const RERANK_FAILED: &str = "rerank_failed";
/// Share of the query's words, weighted by rarity, that the best covering
/// chunk must hold for the keyword branch to answer at all. Under it the
/// chunks only share words like "bao lâu" or "the" with the question. It
/// decides on the query, not on each chunk: the second source of a question
/// with several conditions often covers little of it. Calibrated on the dev
/// set (L07-T04, ADR 0009).
pub const MIN_COVERAGE: f64 = 0.20;
/// Rarity is weighed as if the scope had at least this many chunks: in a
/// scope of one or two documents every word looks common, and one word of
/// the question missing there would outweigh all the words found.
const MIN_RARITY_CHUNKS: f64 = 50.0;

/// What a search runs, once the request and the model are known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plan {
    Keyword,
    Hybrid,
    Vector,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Auto,
    Keyword,
    Hybrid,
    Vector,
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
    /// Whether a reranker decided the order and the evidence. Kept inside
    /// the Hub (evaluation); callers read [`Self::warnings`].
    pub reranked: bool,
    /// `ok`, `no_match`, `conflict` (two visible versions of one rule in
    /// effect, both returned) or `insufficient_evidence` (the best group
    /// does not fit in `k`; `truncated` is set).
    pub status: &'static str,
    pub truncated: bool,
    pub warnings: Vec<&'static str>,
    pub hits: Vec<Hit>,
}

fn check_request(req: &SearchRequest<'_>) -> Result<(usize, Asked), SearchError> {
    let k = req.k.unwrap_or(DEFAULT_K);
    if !(1..=MAX_K).contains(&k) {
        return Err(SearchError::Invalid("invalid_k"));
    }
    let asked = match req.mode {
        None | Some("auto") => Asked::Auto,
        Some("keyword") => Asked::Keyword,
        Some("hybrid") => Asked::Hybrid,
        Some("vector") if req.eval_modes => Asked::Vector,
        Some(_) => return Err(SearchError::Invalid("invalid_mode")),
    };
    match req.kind {
        None | Some("any" | "document") => {}
        Some(_) => return Err(SearchError::Invalid("invalid_kind")),
    }
    Ok((k, asked))
}

/// Chunks in `sets` without a vector of `model_id` (not embedded yet).
pub(crate) fn missing_vectors(
    conn: &Connection,
    sets: &str,
    model_id: &str,
) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT count(*) FROM chunks c
         WHERE c.chunk_set_id IN (SELECT value FROM json_each(?1))
           AND NOT EXISTS (SELECT 1 FROM chunk_embeddings ce
                           WHERE ce.chunk_pk = c.pk AND ce.model_id = ?2)",
        params![sets, model_id],
        |row| row.get(0),
    )
}

/// The plan, the query vector it uses, and the fallback warning.
type Planned<'v> = (Plan, Option<QueryVector<'v>>, Option<&'static str>);

/// LAN08: `auto` falls back to keywords with a warning whenever vectors
/// cannot serve the whole scope (no model loaded, query not embedded, the
/// snapshot's chunks not all embedded yet), so a new revision is always
/// found; an explicit `hybrid` (or `vector`) fails instead. Keyword results
/// are never reported as hybrid.
fn plan<'v>(
    conn: &Connection,
    scope: &Scope,
    asked: Asked,
    vectors: Vectors<'v>,
) -> SearchResult<Planned<'v>> {
    if asked == Asked::Keyword {
        return Ok(Ok((Plan::Keyword, None, None)));
    }
    let unavailable = match vectors {
        Vectors::Off => None,
        Vectors::Unavailable(why) => Some(why),
        Vectors::Ready(query) => {
            if missing_vectors(conn, &scope.chunk_sets_json(), query.model_id)? > 0 {
                Some("embedding_pending")
            } else {
                let plan = if asked == Asked::Vector {
                    Plan::Vector
                } else {
                    Plan::Hybrid
                };
                return Ok(Ok((plan, Some(query), None)));
            }
        }
    };
    Ok(match asked {
        Asked::Auto => Ok((Plan::Keyword, None, unavailable)),
        _ => Err(SearchError::Unavailable("hybrid_unavailable")),
    })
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
    let (k, asked) = match check_request(req) {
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
    let (plan, query_vector, fallback) = match plan(conn, &scope, asked, req.vectors)? {
        Ok(planned) => planned,
        Err(error) => return Ok(Err(error)),
    };
    let mut response = SearchResponse {
        project_id: project_id.to_owned(),
        snapshot: scope.snapshot_id.clone(),
        mode_used: match plan {
            Plan::Keyword => "keyword",
            Plan::Hybrid => "hybrid",
            Plan::Vector => "vector",
        },
        reranked: false,
        status: "no_match",
        truncated: false,
        warnings: fallback.into_iter().collect(),
        hits: Vec::new(),
    };
    if scope.docs.is_empty() {
        return Ok(Ok(response));
    }
    let sets = scope.chunk_sets_json();
    // Both branches only ever see chunks of the caller's scope: forbidden
    // documents are gone before any top-k.
    let found = if plan == Plan::Vector {
        Vec::new()
    } else {
        candidates(conn, &query, &sets)?
    };
    let keywords = if found.is_empty() {
        Keywords::default()
    } else {
        let floor = req.min_coverage.filter(|_| req.eval_modes);
        rank(
            &scope,
            &query,
            &stats(conn, &sets)?,
            &found,
            floor.unwrap_or(MIN_COVERAGE),
        )
    };
    let near = match query_vector {
        Some(vector) => vector_candidates(conn, &scope, &query, &sets, &vector)?,
        None => Vec::new(),
    };
    // Best first, so what is over the floor is a prefix.
    let floor = query_vector.map_or(0.0, |v| f64::from(v.min_similarity));
    let near_enough = &near[..near.partition_point(|(similarity, _)| *similarity >= floor)];
    let ranked = match plan {
        Plan::Keyword => keywords.evidence().to_vec(),
        Plan::Vector => near_enough
            .iter()
            .map(|(_, c)| (c, heading_match(&query, c)))
            .collect(),
        Plan::Hybrid => {
            let by_rank = || fuse(&scope, &query, keywords.evidence(), near_enough);
            match req.reranking {
                Reranking::Off => by_rank(),
                Reranking::Unavailable(why) => {
                    response.warnings.push(why);
                    by_rank()
                }
                Reranking::Ready(by) => {
                    let mut all = fuse(&scope, &query, &keywords.ranked, &near);
                    all.truncate(RERANK_CANDIDATES);
                    let asked = all.len();
                    let scores = scores(req.query, &all, &by);
                    if scores.as_ref().is_ok_and(|s| s.len() < asked) {
                        response.warnings.push(RERANK_PARTIAL);
                    }
                    match scores.map(|scores| rerank(&scope, all, &scores, &by)) {
                        // Typed without diacritics, a question scores low
                        // even against its own answer: a refusal says
                        // nothing there, the two branches decide.
                        Ok(kept) if kept.is_empty() && !has_marks(req.query) => by_rank(),
                        Ok(kept) => {
                            response.reranked = true;
                            kept
                        }
                        Err(why) => {
                            response.warnings.push(why);
                            by_rank()
                        }
                    }
                }
            }
        }
    };
    if ranked.is_empty() {
        return Ok(Ok(response));
    }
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

/// The keyword branch: candidates best first, each with whether a heading
/// matched, and whether any of them is evidence.
#[derive(Default)]
struct Keywords<'a> {
    ranked: Vec<(&'a Candidate, bool)>,
    is_evidence: bool,
}

impl<'a> Keywords<'a> {
    /// The candidates when one of them is evidence, else none: the choice
    /// is made for the question, not for each chunk.
    fn evidence(&self) -> &[(&'a Candidate, bool)] {
        if self.is_evidence { &self.ranked } else { &[] }
    }
}

/// Scores candidates over the scope's statistics; best first, then path
/// and chunk order.
///
/// Chunks about other codes only ([`other_code`]) are left out. One chunk
/// is evidence when it has a code asked for or covers `min_coverage` of the
/// query's words.
fn rank<'a>(
    scope: &Scope,
    query: &Query,
    stats: &Stats,
    found: &'a [Candidate],
    min_coverage: f64,
) -> Keywords<'a> {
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
    let chunks = stats.chunks.max(MIN_RARITY_CHUNKS);
    let rarity: Vec<f64> = df.iter().map(|n| idf(chunks, *n)).collect();
    let all_words: f64 = rarity.iter().take(query.words.len()).sum();
    let is_evidence = |f: &Fields<'_>| {
        let covered: f64 = query
            .words
            .iter()
            .zip(&rarity)
            .filter(|(word, _)| (0..2).any(|i| f.tokens[i].contains(&word.as_str())))
            .map(|(_, weight)| weight)
            .sum();
        covered >= min_coverage * all_words
            || query
                .codes
                .iter()
                .any(|c| f.tokens[2].contains(&c.as_str()))
    };
    let about: Vec<(&Candidate, &Fields<'_>)> = found
        .iter()
        .zip(&fields)
        .filter(|(candidate, _)| !other_code(query, candidate))
        .collect();
    let is_evidence = about.iter().any(|(_, f)| is_evidence(f));
    let mut scored: Vec<(f64, &str, i64, &Candidate, bool)> = about
        .into_iter()
        .filter_map(|(candidate, f)| {
            let path = scope.doc_by_set(&candidate.chunk_set_id)?.path.as_str();
            Some((
                score(stats, f, &terms, &df),
                path,
                candidate.ordinal,
                candidate,
                heading_match(query, candidate),
            ))
        })
        .collect();
    best_first(&mut scored);
    Keywords {
        ranked: scored.into_iter().map(|(_, _, _, c, h)| (c, h)).collect(),
        is_evidence,
    }
}

/// Highest score first; equal scores by path, then chunk order, so the
/// same scope and query always give the same order.
fn best_first(scored: &mut [(f64, &str, i64, &Candidate, bool)]) {
    scored.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| a.1.cmp(b.1))
            .then_with(|| a.2.cmp(&b.2))
            .then(Ordering::Equal)
    });
}

/// Whether the query names an item by its code and the chunk names other
/// items only: `PAY-4090` is no answer to `PAY-409`, however close the
/// rest reads. Times and amounts name nothing ([`names_item`]).
fn other_code(query: &Query, candidate: &Candidate) -> bool {
    let codes: Vec<&str> = candidate.keys[2].split_whitespace().collect();
    query.codes.iter().any(|c| names_item(c))
        && codes.iter().any(|c| names_item(c))
        && !query.codes.iter().any(|c| codes.contains(&c.as_str()))
}

/// Whether a letter of the question is outside plain ASCII, as Vietnamese
/// typed with its diacritics has.
fn has_marks(question: &str) -> bool {
    question.chars().any(|c| c.is_alphabetic() && !c.is_ascii())
}

/// Whether a query word is in the chunk's headings or path.
fn heading_match(query: &Query, candidate: &Candidate) -> bool {
    let heading: Vec<&str> = candidate.keys[0].split_whitespace().collect();
    query.words.iter().any(|w| heading.contains(&w.as_str()))
}

/// Exact cosine (dot product of unit vectors) of the query with every
/// chunk of the scope that has a vector of the query's model; at most
/// [`BRANCH_CANDIDATES`] with their similarity, best first, none about other
/// codes only ([`other_code`]). The caller applies `min_similarity`.
fn vector_candidates(
    conn: &Connection,
    scope: &Scope,
    query: &Query,
    sets: &str,
    vector: &QueryVector<'_>,
) -> rusqlite::Result<Vec<(f64, Candidate)>> {
    let mut stmt = conn.prepare_cached(
        "SELECT c.id, c.chunk_set_id, c.ordinal, c.line_start, c.heading, c.section_path,
                c.source_text, f.heading, f.body, f.codes, e.vector
         FROM chunks c
         JOIN chunk_embeddings ce ON ce.chunk_pk = c.pk AND ce.model_id = ?2
              AND ce.project_id = ?3
         JOIN embeddings e ON e.project_id = ce.project_id AND e.model_id = ce.model_id
              AND e.input_key = ce.input_key
         JOIN chunks_fts f ON f.rowid = c.pk
         WHERE c.chunk_set_id IN (SELECT value FROM json_each(?1))",
    )?;
    let rows = stmt.query_map(params![sets, vector.model_id, scope.project_id], |row| {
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
            row.get::<_, Vec<u8>>(10)?,
        ))
    })?;
    let mut near: Vec<(f64, Candidate)> = Vec::new();
    for row in rows {
        let (candidate, bytes) = row?;
        // A vector of other dimensions is not of this model: never used.
        let Some(similarity) = cosine(vector.values, &bytes) else {
            continue;
        };
        if other_code(query, &candidate) {
            continue;
        }
        near.push((similarity, candidate));
    }
    let mut scored: Vec<(f64, &str, i64, &Candidate, bool)> = near
        .iter()
        .filter_map(|(similarity, c)| {
            let path = scope.doc_by_set(&c.chunk_set_id)?.path.as_str();
            Some((*similarity, path, c.ordinal, c, false))
        })
        .collect();
    best_first(&mut scored);
    Ok(scored
        .into_iter()
        .take(BRANCH_CANDIDATES)
        .map(|(similarity, _, _, c, _)| (similarity, c.clone()))
        .collect())
}

/// Dot product of `query` with a stored little-endian f32 vector, or
/// `None` if the stored vector has other dimensions or is not finite.
fn cosine(query: &[f32], stored: &[u8]) -> Option<f64> {
    if stored.len() != query.len() * 4 {
        return None;
    }
    let mut sum = 0.0f64;
    for (q, bytes) in query.iter().zip(stored.as_chunks::<4>().0) {
        let x = f32::from_le_bytes(*bytes);
        if !x.is_finite() {
            return None;
        }
        sum += f64::from(*q) * f64::from(x);
    }
    Some(sum)
}

/// Reciprocal rank fusion of the two branches, each cut to
/// [`BRANCH_CANDIDATES`]: a chunk scores `1 / (60 + rank)` in each list it
/// is in (rank from 1), summed; one chunk appears once. Only the order is
/// used: the sums are not probabilities and never leave the Hub.
fn fuse<'a>(
    scope: &Scope,
    query: &Query,
    keyword: &[(&'a Candidate, bool)],
    near: &'a [(f64, Candidate)],
) -> Vec<(&'a Candidate, bool)> {
    let mut fused: Vec<(f64, &'a Candidate, bool)> = Vec::new();
    let mut add = |rank: usize, candidate: &'a Candidate, matched: bool| {
        let share = 1.0 / (RRF_K + (rank + 1) as f64);
        match fused
            .iter_mut()
            .find(|(_, c, _)| c.chunk_id == candidate.chunk_id)
        {
            Some(entry) => {
                entry.0 += share;
                entry.2 |= matched;
            }
            None => fused.push((share, candidate, matched)),
        }
    };
    for (rank, (candidate, matched)) in keyword.iter().take(BRANCH_CANDIDATES).enumerate() {
        add(rank, candidate, *matched);
    }
    for (rank, (_, candidate)) in near.iter().take(BRANCH_CANDIDATES).enumerate() {
        add(rank, candidate, heading_match(query, candidate));
    }
    let mut scored: Vec<(f64, &str, i64, &Candidate, bool)> = fused
        .into_iter()
        .filter_map(|(score, c, matched)| {
            let path = scope.doc_by_set(&c.chunk_set_id)?.path.as_str();
            Some((score, path, c.ordinal, c, matched))
        })
        .collect();
    best_first(&mut scored);
    scored.into_iter().map(|(_, _, _, c, h)| (c, h)).collect()
}

/// The reranker's scores of heading and text (not the path) of the
/// candidates, or of the first of them, at least [`RERANK_ENOUGH`].
/// Otherwise the warning to give.
fn scores(
    question: &str,
    candidates: &[(&Candidate, bool)],
    by: &Rerank<'_>,
) -> Result<Vec<f32>, &'static str> {
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let passages: Vec<String> = candidates
        .iter()
        .map(|(c, _)| format!("{}\n\n{}", c.section_path, c.source_text))
        .collect();
    let scores = (by.scores)(question, passages)?;
    let enough = candidates.len().min(RERANK_ENOUGH)..=candidates.len();
    if !enough.contains(&scores.len()) || scores.iter().any(|s| !s.is_finite()) {
        return Err(RERANK_FAILED);
    }
    Ok(scores)
}

/// The scored candidates, best first; empty when the best is under
/// `by.min_best`. One without a score is left out.
fn rerank<'a>(
    scope: &Scope,
    fused: Vec<(&'a Candidate, bool)>,
    scores: &[f32],
    by: &Rerank<'_>,
) -> Vec<(&'a Candidate, bool)> {
    let mut scored: Vec<(f64, &str, i64, &Candidate, bool)> = fused
        .into_iter()
        .zip(scores)
        .filter_map(|((c, matched), score)| {
            let path = scope.doc_by_set(&c.chunk_set_id)?.path.as_str();
            Some((f64::from(*score), path, c.ordinal, c, matched))
        })
        .collect();
    best_first(&mut scored);
    if scored.first().is_none_or(|s| s.0 < f64::from(by.min_best)) {
        return Vec::new();
    }
    scored.retain(|s| s.0 >= f64::from(by.min_each));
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
