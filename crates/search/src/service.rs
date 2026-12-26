//! Search over the caller's scope (L03-T03, PLAN 4.2 `POST P/search`).

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use rag_auth::Principal;
use rag_index::fold::names_item;
use rag_store::rusqlite::{self, Connection, OptionalExtension, params};

use crate::evidence::Caller;
use crate::excerpt::{excerpt, short_heading, short_section};
use crate::query::Query;
use crate::rank::{Counts, Stats, Terms, idf, score};
use crate::scope::{Channel, GitMark, Scope, scope};
use crate::vectors::{VectorCache, each_set};
use crate::{DEFAULT_K, MAX_K, SearchError, SearchResult};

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
    /// Vectors kept from earlier searches; without it they are all read
    /// from the database.
    pub vector_cache: Option<&'a VectorCache>,
    /// What the Hub can do to rerank hybrid candidates.
    pub reranking: Reranking<'a>,
    /// Where to add up the time of each step (L13-T01).
    pub timer: Option<&'a Timer>,
}

/// Time a search spent in the database, by step, over all its attempts. The
/// Hub measures the rest itself (embedding the question, reranking). It
/// never leaves the Hub with the reply.
#[derive(Debug, Default)]
pub struct Timer {
    /// Deciding what the caller may read, before and after the search.
    pub access: Cell<Duration>,
    /// Keyword candidates: full-text query and BM25.
    pub keyword: Cell<Duration>,
    /// Vector candidates: similarity with every vector of the scope.
    pub vector: Cell<Duration>,
}

/// Runs `f` and adds its time to the step `of` picks.
fn timed<T>(
    timer: Option<&Timer>,
    of: impl Fn(&Timer) -> &Cell<Duration>,
    f: impl FnOnce() -> T,
) -> T {
    let started = Instant::now();
    let value = f();
    if let Some(step) = timer.map(of) {
        step.set(step.get() + started.elapsed());
    }
    value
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
pub const MIN_RARITY_CHUNKS: f64 = 50.0;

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
    /// The commit the text was sent from, when it came from a repository.
    pub git: Option<GitMark>,
    /// Verified heading above the chunk, shown apart from the quote.
    pub heading: String,
    pub section_path: String,
    /// Lines of `excerpt` in the document (from 1).
    pub line_start: usize,
    pub line_end: usize,
    /// A substring of the chunk's `source_text`, at most 520 characters.
    pub excerpt: String,
    /// The chunk has more text than `excerpt`: only then can `get_chunk`
    /// add anything.
    pub partial: bool,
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

/// A chunk of the caller's scope that may answer: what ranking it needs.
/// Thousands can match and a few reach the answer, so the text is read
/// later and only for those ([`Texts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Candidate {
    pk: i64,
    /// Its document, by position in the scope.
    doc: usize,
    ordinal: i64,
    /// Whether a query word is in the chunk's headings or path.
    heading_match: bool,
}

struct Text {
    chunk_id: String,
    line_start: usize,
    heading: String,
    section_path: String,
    source_text: String,
}

/// Texts read in one go while looking for the next candidates.
const TEXTS_AT_ONCE: usize = 16;

/// The text of candidates, read once each and only when asked for.
struct Texts<'c> {
    conn: &'c Connection,
    /// `None` for a chunk deleted since it was found: the snapshot has
    /// moved, and the check before answering will say so.
    read: HashMap<i64, Option<Rc<Text>>>,
}

impl<'c> Texts<'c> {
    fn new(conn: &'c Connection) -> Self {
        Self {
            conn,
            read: HashMap::new(),
        }
    }

    /// The text of the first of `candidates`, read together with the next
    /// ones.
    fn first(&mut self, candidates: &[Candidate]) -> rusqlite::Result<Option<Rc<Text>>> {
        let Some(first) = candidates.first() else {
            return Ok(None);
        };
        if let Some(read) = self.read.get(&first.pk) {
            return Ok(read.clone());
        }
        let wanted: Vec<i64> = candidates
            .iter()
            .take(TEXTS_AT_ONCE)
            .map(|c| c.pk)
            .filter(|pk| !self.read.contains_key(pk))
            .collect();
        let mut stmt = self.conn.prepare_cached(
            "SELECT pk, id, line_start, heading, section_path, source_text
             FROM chunks WHERE pk IN (SELECT value FROM json_each(?1))",
        )?;
        let mut rows = stmt.query([json_numbers(&wanted)])?;
        while let Some(row) = rows.next()? {
            let text = Text {
                chunk_id: row.get(1)?,
                line_start: usize::try_from(row.get::<_, i64>(2)?).unwrap_or(1),
                heading: row.get(3)?,
                section_path: row.get(4)?,
                source_text: row.get(5)?,
            };
            self.read.insert(row.get(0)?, Some(Rc::new(text)));
        }
        for pk in wanted {
            self.read.entry(pk).or_default();
        }
        Ok(self.read.get(&first.pk).cloned().flatten())
    }
}

/// A JSON array of numbers, for `json_each(?)` parameters.
fn json_numbers(numbers: &[i64]) -> String {
    let list: Vec<String> = numbers.iter().map(i64::to_string).collect();
    format!("[{}]", list.join(","))
}

/// Ranked candidates with their text, one by one. A chunk that repeats a
/// better ranked one is left out: the same text in the same section of the
/// same document version. The same text under another heading, or in another
/// document, says something of its own (or confirms the first) and stays.
struct Distinct<'r> {
    ranked: &'r [Candidate],
    seen: HashSet<(usize, String, String)>,
}

impl<'r> Distinct<'r> {
    fn new(ranked: &'r [Candidate]) -> Self {
        Self {
            ranked,
            seen: HashSet::new(),
        }
    }

    fn next(&mut self, texts: &mut Texts<'_>) -> rusqlite::Result<Option<(Candidate, Rc<Text>)>> {
        while let Some((candidate, rest)) = self.ranked.split_first() {
            let text = texts.first(self.ranked)?;
            self.ranked = rest;
            if let Some(text) = text
                && self.seen.insert((
                    candidate.doc,
                    text.section_path.clone(),
                    text.source_text.clone(),
                ))
            {
                return Ok(Some((*candidate, text)));
            }
        }
        Ok(None)
    }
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

/// Position in the scope of each visible chunk set.
fn docs_by_set(scope: &Scope) -> HashMap<&str, usize> {
    let sets = scope.docs.iter().map(|doc| doc.chunk_set_id.as_str());
    sets.zip(0..).collect()
}

/// The chunks of the scope that have a term of the query, with how often.
/// Chunks about other codes only ([`other_code`]) are marked.
fn matches(
    conn: &Connection,
    scope: &Scope,
    query: &Query,
    terms: &Terms,
    sets: &str,
) -> rusqlite::Result<Vec<Match>> {
    let docs = docs_by_set(scope);
    let mut stmt = conn.prepare_cached(
        "SELECT c.pk, c.chunk_set_id, c.ordinal, chunks_fts.heading, chunks_fts.body, chunks_fts.codes
         FROM chunks_fts JOIN chunks c ON c.pk = chunks_fts.rowid
         WHERE chunks_fts MATCH ?1 AND c.chunk_set_id IN (SELECT value FROM json_each(?2))",
    )?;
    let mut rows = stmt.query(params![query.fts_expression(), sets])?;
    let mut found = Vec::new();
    while let Some(row) = rows.next()? {
        let Some(doc) = docs.get(row.get_ref(1)?.as_str()?) else {
            continue;
        };
        let codes = row.get_ref(5)?.as_str()?;
        let counts = terms.count([row.get_ref(3)?.as_str()?, row.get_ref(4)?.as_str()?, codes]);
        found.push(Match {
            candidate: Candidate {
                pk: row.get(0)?,
                doc: *doc,
                ordinal: row.get(2)?,
                heading_match: counts.heading_has(query.words.len()),
            },
            counts,
            other_code: other_code(query, codes),
        });
    }
    Ok(found)
}

struct Match {
    candidate: Candidate,
    counts: Counts,
    other_code: bool,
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
        let current = match timed(
            req.timer,
            |t| &t.access,
            || {
                scope(
                    conn,
                    caller.principal,
                    caller.project_id,
                    caller.channel,
                    caller.now,
                )
            },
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
    let scope = match timed(
        req.timer,
        |t| &t.access,
        || scope(conn, principal, project_id, channel, now),
    )? {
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
    let keywords = if plan == Plan::Vector {
        Keywords::default()
    } else {
        let floor = req.min_coverage.filter(|_| req.eval_modes);
        timed(
            req.timer,
            |t| &t.keyword,
            || -> rusqlite::Result<_> {
                let terms = Terms::new(&query.words, &query.codes);
                let found = matches(conn, &scope, &query, &terms, &sets)?;
                if found.is_empty() {
                    return Ok(Keywords::default());
                }
                Ok(rank(
                    &scope,
                    &query,
                    &terms,
                    &stats(conn, &sets)?,
                    &found,
                    floor.unwrap_or(MIN_COVERAGE),
                ))
            },
        )?
    };
    let near = match query_vector {
        Some(vector) => timed(
            req.timer,
            |t| &t.vector,
            || vector_candidates(conn, &scope, &query, &vector, req.vector_cache),
        )?,
        None => Vec::new(),
    };
    // Best first, so what is over the floor is a prefix.
    let floor = query_vector.map_or(0.0, |v| f64::from(v.min_similarity));
    let near_enough = &near[..near.partition_point(|(similarity, _)| *similarity >= floor)];
    let mut texts = Texts::new(conn);
    let ranked = match plan {
        Plan::Keyword => keywords.evidence().to_vec(),
        Plan::Vector => near_enough.iter().map(|(_, c)| *c).collect(),
        Plan::Hybrid => {
            let by_rank = || fuse(&scope, keywords.evidence(), near_enough);
            match req.reranking {
                Reranking::Off => by_rank(),
                Reranking::Unavailable(why) => {
                    response.warnings.push(why);
                    by_rank()
                }
                Reranking::Ready(by) => {
                    let fused = fuse(&scope, &keywords.ranked, &near);
                    let mut distinct = Distinct::new(&fused);
                    let mut all = Vec::with_capacity(RERANK_CANDIDATES);
                    while all.len() < RERANK_CANDIDATES
                        && let Some(one) = distinct.next(&mut texts)?
                    {
                        all.push(one);
                    }
                    let asked = all.len();
                    let scores = scores(req.query, &all, &by);
                    if scores.as_ref().is_ok_and(|s| s.len() < asked) {
                        response.warnings.push(RERANK_PARTIAL);
                    }
                    match scores.map(|scores| rerank(&scope, &all, &scores, &by)) {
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
    let (picks, truncated) = select(&mut texts, &scope, &ranked, k)?;
    response.hits = picks
        .into_iter()
        .filter_map(|pick| {
            let doc = scope.docs.get(pick.candidate.doc)?;
            let text = pick.text;
            let quote = excerpt(&text.source_text, text.line_start, &query);
            Some(Hit {
                doc_id: doc.document_id.clone(),
                revision: doc.revision_id.clone(),
                chunk_id: text.chunk_id.clone(),
                path: doc.path.clone(),
                git: doc.git.clone(),
                heading: short_heading(&text.heading),
                section_path: short_section(&text.section_path),
                line_start: quote.line_start,
                line_end: quote.line_end,
                partial: quote.partial,
                excerpt: quote.text,
                heading_match: pick.candidate.heading_match,
                source_url: source_url(
                    base_url,
                    project_id,
                    &doc.document_id,
                    &doc.revision_id,
                    quote.line_start,
                    quote.line_end,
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
    text: Rc<Text>,
    relation: Option<&'static str>,
    related: Option<String>,
}

/// The best chunk of `document_id` for this query: its best ranked
/// candidate, else its first chunk (an exception need not match the
/// query to be required).
fn best_chunk(
    texts: &mut Texts<'_>,
    scope: &Scope,
    ranked: &[Candidate],
    document_id: &str,
) -> rusqlite::Result<Option<(Candidate, Rc<Text>)>> {
    let Some(doc) = scope.docs.iter().position(|d| d.document_id == document_id) else {
        return Ok(None);
    };
    let candidate = match ranked.iter().find(|c| c.doc == doc) {
        Some(candidate) => *candidate,
        None => {
            let first = texts
                .conn
                .query_row(
                    "SELECT pk, ordinal FROM chunks WHERE chunk_set_id = ?1 ORDER BY ordinal LIMIT 1",
                    [&scope.docs[doc].chunk_set_id],
                    |row| {
                        Ok(Candidate {
                            pk: row.get(0)?,
                            doc,
                            ordinal: row.get(1)?,
                            heading_match: false,
                        })
                    },
                )
                .optional()?;
            let Some(first) = first else {
                return Ok(None);
            };
            first
        }
    };
    Ok(texts.first(&[candidate])?.map(|text| (candidate, text)))
}

/// Takes ranked chunks in order, each with its group (required exceptions
/// and conflicting versions not yet taken), the whole group or nothing.
/// Stops at the first group that does not fit in `k` (`truncated`): an
/// exception is never cut to keep its rule.
fn select(
    texts: &mut Texts<'_>,
    scope: &Scope,
    ranked: &[Candidate],
    k: usize,
) -> rusqlite::Result<(Vec<Pick>, bool)> {
    let mut picks: Vec<Pick> = Vec::new();
    let mut docs_in: Vec<String> = Vec::new();
    let mut distinct = Distinct::new(ranked);
    while picks.len() < k
        && let Some((candidate, text)) = distinct.next(texts)?
    {
        if picks.iter().any(|p| p.candidate.pk == candidate.pk) {
            continue;
        }
        let Some(doc) = scope.docs.get(candidate.doc) else {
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
            match best_chunk(texts, scope, ranked, &other)? {
                Some((candidate, text)) => members.push(Pick {
                    candidate,
                    text,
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
            candidate,
            text,
            relation: None,
            related: None,
        });
        docs_in.push(lead);
        for member in members {
            if let Some(doc) = scope.docs.get(member.candidate.doc) {
                docs_in.push(doc.document_id.clone());
            }
            picks.push(member);
        }
    }
    Ok((picks, false))
}

/// The keyword branch: candidates best first, and whether any of them is
/// evidence.
#[derive(Default)]
struct Keywords {
    ranked: Vec<Candidate>,
    is_evidence: bool,
}

impl Keywords {
    /// The candidates when one of them is evidence, else none: the choice
    /// is made for the question, not for each chunk.
    fn evidence(&self) -> &[Candidate] {
        if self.is_evidence { &self.ranked } else { &[] }
    }
}

/// Scores candidates over the scope's statistics; best first, then path
/// and chunk order.
///
/// Chunks about other codes only ([`other_code`]) are left out. One chunk
/// is evidence when it has a code asked for or covers `min_coverage` of the
/// query's words.
fn rank(
    scope: &Scope,
    query: &Query,
    terms: &Terms,
    stats: &Stats,
    found: &[Match],
    min_coverage: f64,
) -> Keywords {
    let df: Vec<f64> = (0..terms.len())
        .map(|i| found.iter().filter(|m| m.counts.has(terms, i)).count() as f64)
        .collect();
    let chunks = stats.chunks.max(MIN_RARITY_CHUNKS);
    let rarity: Vec<f64> = df.iter().map(|n| idf(chunks, *n)).collect();
    // The terms are the query's words, then its codes.
    let words = query.words.len();
    let all_words: f64 = rarity.iter().take(words).sum();
    let is_evidence = |m: &Match| {
        let covered: f64 = rarity
            .iter()
            .take(words)
            .enumerate()
            .filter(|(i, _)| m.counts.has(terms, *i))
            .map(|(_, weight)| weight)
            .sum();
        covered >= min_coverage * all_words || (words..terms.len()).any(|i| m.counts.has(terms, i))
    };
    let about = || found.iter().filter(|m| !m.other_code);
    let is_evidence = about().any(is_evidence);
    let mut scored: Vec<(f64, Candidate)> = about()
        .map(|m| (score(stats, &m.counts, terms, &df), m.candidate))
        .collect();
    best_first(scope, &mut scored);
    Keywords {
        ranked: scored.into_iter().map(|(_, c)| c).collect(),
        is_evidence,
    }
}

/// Highest score first; equal scores by path, then chunk order, so the
/// same scope and query always give the same order.
fn best_first(scope: &Scope, scored: &mut [(f64, Candidate)]) {
    scored.sort_by(|(a_score, a), (b_score, b)| {
        b_score
            .total_cmp(a_score)
            .then_with(|| scope.docs[a.doc].path.cmp(&scope.docs[b.doc].path))
            .then_with(|| a.ordinal.cmp(&b.ordinal))
    });
}

/// Whether the query names an item by its code and the chunk, by its
/// `codes`, names other items only: `PAY-4090` is no answer to `PAY-409`,
/// however close the rest reads. Times and amounts name nothing
/// ([`names_item`]).
fn other_code(query: &Query, codes: &str) -> bool {
    let codes = || codes.split_ascii_whitespace();
    query.codes.iter().any(|c| names_item(c))
        && codes().any(names_item)
        && !codes().any(|c| query.codes.iter().any(|asked| asked == c))
}

/// Whether a letter of the question is outside plain ASCII, as Vietnamese
/// typed with its diacritics has.
fn has_marks(question: &str) -> bool {
    question.chars().any(|c| c.is_alphabetic() && !c.is_ascii())
}

/// Exact cosine (dot product of unit vectors) of the query with every
/// chunk of the scope that has a vector of the query's model; at most
/// [`BRANCH_CANDIDATES`] with their similarity, best first, none about other
/// codes only ([`other_code`]). The caller applies `min_similarity`.
fn vector_candidates(
    conn: &Connection,
    scope: &Scope,
    query: &Query,
    vector: &QueryVector<'_>,
    cache: Option<&VectorCache>,
) -> rusqlite::Result<Vec<(f64, Candidate)>> {
    let asked = asked_codes(conn, scope, query)?;
    let mut all: Vec<(f64, usize, i64)> = Vec::new();
    let mut doc = 0;
    each_set(
        conn,
        cache,
        scope.docs.iter().map(|d| d.chunk_set_id.as_str()),
        vector.model_id,
        vector.values.len(),
        |set| {
            for (chunk, similarity) in set.similarities(vector.values) {
                let other_code = chunk.names_items
                    && asked
                        .as_ref()
                        .is_some_and(|asked| !asked.contains(&(doc, chunk.ordinal)));
                if !other_code {
                    all.push((similarity, doc, chunk.ordinal));
                }
            }
            doc += 1;
        },
    )?;
    all.sort_unstable_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| scope.docs[a.1].path.cmp(&scope.docs[b.1].path))
            .then_with(|| a.2.cmp(&b.2))
    });
    let words = Terms::new(&query.words, &[]);
    let mut headings = conn.prepare_cached(
        "SELECT c.pk, f.heading FROM chunks c JOIN chunks_fts f ON f.rowid = c.pk
         WHERE c.chunk_set_id = ?1 AND c.ordinal = ?2",
    )?;
    let mut near = Vec::with_capacity(BRANCH_CANDIDATES);
    for (similarity, doc, ordinal) in all.into_iter().take(BRANCH_CANDIDATES) {
        let mut rows = headings.query(params![scope.docs[doc].chunk_set_id, ordinal])?;
        // Gone since: the snapshot has moved, and the check before
        // answering will say so.
        let Some(row) = rows.next()? else {
            continue;
        };
        let heading = words.count([row.get_ref(1)?.as_str()?, "", ""]);
        near.push((
            similarity,
            Candidate {
                pk: row.get(0)?,
                doc,
                ordinal,
                heading_match: heading.heading_has(words.len()),
            },
        ));
    }
    Ok(near)
}

/// The chunks, by document and place, that have a code asked for; `None`
/// when the query names no item, so that no chunk is left out for its codes
/// ([`other_code`]).
fn asked_codes(
    conn: &Connection,
    scope: &Scope,
    query: &Query,
) -> rusqlite::Result<Option<HashSet<(usize, i64)>>> {
    if !query.codes.iter().any(|c| names_item(c)) {
        return Ok(None);
    }
    let codes = Query {
        words: Vec::new(),
        codes: query.codes.clone(),
    };
    let docs = docs_by_set(scope);
    let mut stmt = conn.prepare_cached(
        "SELECT c.chunk_set_id, c.ordinal
         FROM chunks_fts JOIN chunks c ON c.pk = chunks_fts.rowid
         WHERE chunks_fts MATCH ?1",
    )?;
    let mut rows = stmt.query([codes.fts_expression()])?;
    let mut asked = HashSet::new();
    while let Some(row) = rows.next()? {
        if let Some(doc) = docs.get(row.get_ref(0)?.as_str()?) {
            asked.insert((*doc, row.get(1)?));
        }
    }
    Ok(Some(asked))
}

/// Reciprocal rank fusion of the two branches, each cut to
/// [`BRANCH_CANDIDATES`]: a chunk scores `1 / (60 + rank)` in each list it
/// is in (rank from 1), summed; one chunk appears once. Only the order is
/// used: the sums are not probabilities and never leave the Hub.
fn fuse(scope: &Scope, keyword: &[Candidate], near: &[(f64, Candidate)]) -> Vec<Candidate> {
    let mut fused: Vec<(f64, Candidate)> = Vec::new();
    let mut add = |rank: usize, candidate: &Candidate| {
        let share = 1.0 / (RRF_K + (rank + 1) as f64);
        match fused.iter_mut().find(|(_, c)| c.pk == candidate.pk) {
            Some((score, entry)) => {
                *score += share;
                entry.heading_match |= candidate.heading_match;
            }
            None => fused.push((share, *candidate)),
        }
    };
    for (rank, candidate) in keyword.iter().take(BRANCH_CANDIDATES).enumerate() {
        add(rank, candidate);
    }
    for (rank, (_, candidate)) in near.iter().take(BRANCH_CANDIDATES).enumerate() {
        add(rank, candidate);
    }
    best_first(scope, &mut fused);
    fused.into_iter().map(|(_, c)| c).collect()
}

/// The reranker's scores of heading and text (not the path) of the
/// candidates, or of the first of them, at least [`RERANK_ENOUGH`].
/// Otherwise the warning to give.
fn scores(
    question: &str,
    candidates: &[(Candidate, Rc<Text>)],
    by: &Rerank<'_>,
) -> Result<Vec<f32>, &'static str> {
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let passages: Vec<String> = candidates
        .iter()
        .map(|(_, text)| format!("{}\n\n{}", text.section_path, text.source_text))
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
fn rerank(
    scope: &Scope,
    candidates: &[(Candidate, Rc<Text>)],
    scores: &[f32],
    by: &Rerank<'_>,
) -> Vec<Candidate> {
    let mut scored: Vec<(f64, Candidate)> = candidates
        .iter()
        .zip(scores)
        .map(|((candidate, _), score)| (f64::from(*score), *candidate))
        .collect();
    best_first(scope, &mut scored);
    if scored
        .first()
        .is_none_or(|(best, _)| *best < f64::from(by.min_best))
    {
        return Vec::new();
    }
    scored.retain(|(score, _)| *score >= f64::from(by.min_each));
    scored.into_iter().map(|(_, c)| c).collect()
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
