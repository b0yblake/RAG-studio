//! Reading the index over what the caller may read now (L03-T03, L03-T05,
//! L05-T03; PLAN 4.2): `POST P/search`, `GET P/status` and
//! `GET P/snapshots/{snapshot}/chunks/{chunk}`. Web and REST sessions use
//! the internal channel; a device credential reads only its binding's
//! project, on its binding's channel ([`Reader`]). The JSON is
//! [`rag_search::wire`], shared with MCP from L06.
//!
//! The query travels in the body, never in the URL, and is neither logged
//! nor audited; chunk text is never logged. Only denials are audited,
//! without the query or the chunk. Every reply is counted in bytes, per
//! identity against its budget and per project ([`crate::usage`]).

use std::cell::RefCell;
use std::time::Instant;

use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use rag_auth::AuthError;
use rag_search::evidence::{self, ChunkRequest};
use rag_search::query::Query;
use rag_search::service::{
    self, ModelState, QueryVector, Rerank, Reranking, SearchRequest, SearchResponse, Timer, Vectors,
};
use rag_search::wire::{ChunkReply, SearchReply, StatusReply};
use rag_search::{Caller, SearchError};
use rag_store::rusqlite;
use serde::Deserialize;

use crate::device_routes::Reader;
use crate::measure::{Answered, Spent, Step, Trace};
use crate::models::ModelSlot;
use crate::rerank::NoScores;
use crate::rerankers::RerankSlot;
use crate::routes::{ApiJson, Fail, clock, denial_reason, read};
use crate::server::{AppState, Ctx};
use crate::stop::{Stop, Waiting};
use crate::turns::{Refused, Turn};
use crate::usage::{admit, finish};

/// The warning while the published reranker is loading or broken.
const RERANKER_UNAVAILABLE: &str = "reranker_unavailable";
/// The warning while the published embedding model is loading or broken.
const MODEL_UNAVAILABLE: &str = "model_unavailable";
/// The warnings of a search that asked for vectors and went without.
const FALLBACKS: [&str; 3] = [
    MODEL_UNAVAILABLE,
    "query_embedding_failed",
    "embedding_pending",
];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SearchBody {
    query: String,
    #[serde(default)]
    k: Option<usize>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    kind: Option<String>,
}

/// The query embedded with the model in use, or why it is not. Only for a
/// mode that may use vectors and a query the search will accept; counted
/// apart from document embeddings. Runs off the async workers.
async fn embed_query(state: &AppState, body: &SearchBody) -> Result<QueryEmbedding, Fail> {
    if body.mode.as_deref() == Some("keyword") || Query::parse(&body.query).is_err() {
        return Ok(QueryEmbedding::Off);
    }
    let models = state.models();
    let model = match models.slot() {
        ModelSlot::Off => return Ok(QueryEmbedding::Off),
        ModelSlot::Loading { .. } | ModelSlot::Failed { .. } => {
            return Ok(QueryEmbedding::Unavailable(MODEL_UNAVAILABLE));
        }
        ModelSlot::Ready { model, .. } => model,
    };
    let text = body.query.clone();
    let embedder = model.clone();
    let embedded = tokio::task::spawn_blocking(move || embedder.embed_query(&text))
        .await
        .map_err(|error| Fail::Store(format!("query embedding task: {error}")))?;
    let stats = models.stats();
    match embedded {
        Ok(vector) if vector.len() == model.dimensions() => {
            stats
                .query_embeddings
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(QueryEmbedding::Ready {
                model_id: model.model_id().to_owned(),
                vector,
                min_similarity: models.min_similarity(),
            })
        }
        failed => {
            stats
                .query_failures
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if let Err(error) = failed {
                tracing::warn!(
                    code = error.code(),
                    "query embedding failed; keyword search"
                );
            }
            Ok(QueryEmbedding::Unavailable("query_embedding_failed"))
        }
    }
}

enum QueryEmbedding {
    Off,
    Unavailable(&'static str),
    Ready {
        model_id: String,
        vector: Vec<f32>,
        min_similarity: f32,
    },
}

impl QueryEmbedding {
    fn vectors(&self) -> Vectors<'_> {
        match self {
            Self::Off => Vectors::Off,
            Self::Unavailable(why) => Vectors::Unavailable(why),
            Self::Ready {
                model_id,
                vector,
                min_similarity,
            } => Vectors::Ready(QueryVector {
                model_id,
                values: vector,
                min_similarity: *min_similarity,
            }),
        }
    }
}

/// The caller's turn to search ([`crate::turns`]).
async fn turn(state: &AppState, reader: &Reader) -> Result<Turn, Fail> {
    let who = &reader.principal().user_id;
    match state.turns().take(who, state.search_limits().wait).await {
        Ok(turn) => Ok(turn),
        Err(Refused::TooMany) => Err(AuthError::RateLimited {
            retry_after_secs: 1,
        }
        .into()),
        Err(Refused::Busy) => Err(Fail::Busy),
    }
}

/// The model side of `GET P/status`.
fn model_state(state: &AppState) -> (Option<String>, Option<&'static str>) {
    match state.models().slot() {
        ModelSlot::Off => (None, None),
        ModelSlot::Loading { .. } | ModelSlot::Failed { .. } => (None, Some(MODEL_UNAVAILABLE)),
        ModelSlot::Ready { model, .. } => (Some(model.model_id().to_owned()), None),
    }
}

/// How a search ran, for the measurements. A search that wanted vectors and
/// went without is a fallback; a cold model is told from a broken one.
fn answered(state: &AppState, found: &SearchResponse) -> Answered {
    let fallback = found.warnings.iter().any(|w| FALLBACKS.contains(w));
    let mut notes: Vec<&'static str> = found
        .warnings
        .iter()
        .map(|warning| match *warning {
            MODEL_UNAVAILABLE => match state.models().slot() {
                ModelSlot::Failed { .. } => "model_failed",
                _ => "model_loading",
            },
            other => other,
        })
        .collect();
    if found.reranked {
        notes.push("reranked");
    }
    Answered {
        mode: if fallback {
            "fallback"
        } else {
            found.mode_used
        },
        status: Some(found.status),
        notes,
        passages: found.hits.len(),
    }
}

/// Audits a denied read (without its query or content) and turns the error
/// into the HTTP failure.
async fn denied(
    state: &AppState,
    ctx: &Ctx,
    reader: &Reader,
    action: &'static str,
    project_id: &str,
    error: SearchError,
) -> Fail {
    if let SearchError::Auth(auth) = &error {
        reader
            .record_denial(state, ctx, action, project_id, denial_reason(auth))
            .await;
    }
    Fail::from(error)
}

pub(crate) async fn search(
    State(state): State<AppState>,
    ctx: Ctx,
    reader: Reader,
    mut trace: Trace,
    Path(project_id): Path<String>,
    ApiJson(body): ApiJson<SearchBody>,
) -> Response {
    let stop = Stop::default();
    let _waiting = Waiting(stop.clone());
    let work = async {
        reader
            .check_project(&state, &ctx, "search", &project_id)
            .await?;
        admit(&state, &reader, &project_id)?;
        let queued = Instant::now();
        let deadline = queued + state.models().rerankers().budget();
        let turn = turn(&state, &reader).await?;
        trace.spent.add(Step::Queue, queued.elapsed());
        let embedding = Instant::now();
        let embedded = embed_query(&state, &body).await?;
        if !matches!(embedded, QueryEmbedding::Off) {
            trace.spent.add(Step::Embedding, embedding.elapsed());
        }
        trace.query_embeddings = u64::from(matches!(embedded, QueryEmbedding::Ready { .. }));
        let (credential, hub) = (reader.credential(), state.clone());
        let (actor, channel) = (reader.principal().clone(), reader.channel());
        let project = project_id.clone();
        let base_url = state.site().base_url().to_owned();
        let fixed = state.test_clock();
        let queued = Instant::now();
        let (found, spent) = read(&state, move |conn| {
            if !stop.also_ends(conn) {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
            let spent = RefCell::new(Spent::default());
            spent.borrow_mut().add(Step::Queue, queued.elapsed());
            let timer = Timer::default();
            let now = clock(conn, fixed.clone())?;
            let rerankers = hub.models().rerankers();
            let slot = rerankers.slot();
            let scores = |question: &str, passages: Vec<String>| match &slot {
                RerankSlot::Ready { reranker, .. } => {
                    turn.step_aside();
                    let asked = reranker.ask(question, passages, deadline, &stop);
                    rerankers.stats().count(&asked.outcome);
                    let mut spent = spent.borrow_mut();
                    spent.add(Step::RerankQueue, asked.waited);
                    spent.add(Step::Rerank, asked.scored);
                    asked.outcome.map_err(NoScores::warning)
                }
                _ => Err(RERANKER_UNAVAILABLE),
            };
            let found = service::search(
                conn,
                &actor,
                &project,
                channel,
                &SearchRequest {
                    query: &body.query,
                    k: body.k,
                    mode: body.mode.as_deref(),
                    kind: body.kind.as_deref(),
                    vectors: embedded.vectors(),
                    eval_modes: false,
                    min_coverage: None,
                    vector_cache: Some(hub.models().vectors()),
                    reranking: match &slot {
                        RerankSlot::Off => Reranking::Off,
                        RerankSlot::Loading { .. } | RerankSlot::Failed { .. } => {
                            Reranking::Unavailable(RERANKER_UNAVAILABLE)
                        }
                        RerankSlot::Ready { reranker, .. } => Reranking::Ready(Rerank {
                            scores: &scores,
                            min_best: reranker.scorer().min_best(),
                            min_each: reranker.scorer().min_each(),
                        }),
                    },
                    timer: Some(&timer),
                },
                &base_url,
                &now,
            )?;
            // The search decided account, project and documents again; the
            // credential may have been revoked while it ran.
            let still = credential.recheck(conn, &clock(conn, fixed)?)?;
            let mut spent = spent.into_inner();
            spent.add(Step::Access, timer.access.get());
            spent.add(Step::Keyword, timer.keyword.get());
            spent.add(Step::Vector, timer.vector.get());
            let found = found.and_then(|found| still.map_err(SearchError::from).map(|()| found));
            Ok((found, spent))
        })
        .await?;
        trace.spent.merge(&spent);
        match found {
            Ok(found) => {
                trace.answered = answered(&state, &found);
                Ok((StatusCode::OK, Json(SearchReply::from(found))).into_response())
            }
            Err(error) => Err(denied(&state, &ctx, &reader, "search", &project_id, error).await),
        }
    };
    let result = tokio::time::timeout(state.search_limits().work, work)
        .await
        .unwrap_or(Err(Fail::TookTooLong));
    finish(&state, &ctx, &reader, &project_id, "search", trace, result).await
}

pub(crate) async fn status(
    State(state): State<AppState>,
    ctx: Ctx,
    reader: Reader,
    mut trace: Trace,
    Path(project_id): Path<String>,
) -> Response {
    let result = async {
        reader
            .check_project(&state, &ctx, "status", &project_id)
            .await?;
        admit(&state, &reader, &project_id)?;
        let (actor, channel) = (reader.principal().clone(), reader.channel());
        let project = project_id.clone();
        let base_url = state.site().base_url().to_owned();
        let fixed = state.test_clock();
        let (model_id, unavailable) = model_state(&state);
        let queued = Instant::now();
        let (found, waited) = read(&state, move |conn| {
            let waited = queued.elapsed();
            let now = clock(conn, fixed)?;
            let model = match (&model_id, unavailable) {
                (Some(id), _) => ModelState::Ready(id),
                (None, Some(why)) => ModelState::Unavailable(why),
                (None, None) => ModelState::Off,
            };
            evidence::status_with(
                conn,
                &Caller {
                    principal: &actor,
                    project_id: &project,
                    channel,
                    base_url: &base_url,
                    now: &now,
                },
                model,
            )
            .map(|found| (found, waited))
        })
        .await?;
        trace.spent.add(Step::Queue, waited);
        match found {
            Ok(found) => Ok((StatusCode::OK, Json(StatusReply::from(found))).into_response()),
            Err(error) => Err(denied(&state, &ctx, &reader, "status", &project_id, error).await),
        }
    }
    .await;
    finish(&state, &ctx, &reader, &project_id, "status", trace, result).await
}

/// The only query parameter is `cursor`, at most once; anything else is
/// refused. Cursors are plain ASCII and need no decoding.
fn cursor_param(query: Option<&str>) -> Result<Option<String>, Fail> {
    let mut cursor = None;
    for pair in query
        .unwrap_or_default()
        .split('&')
        .filter(|p| !p.is_empty())
    {
        match pair.split_once('=') {
            Some(("cursor", value)) if cursor.is_none() => cursor = Some(value.to_owned()),
            Some(("cursor", _)) => return Err(AuthError::Invalid("invalid_cursor").into()),
            _ => return Err(AuthError::Invalid("unknown_parameter").into()),
        }
    }
    Ok(cursor)
}

pub(crate) async fn get_chunk(
    State(state): State<AppState>,
    ctx: Ctx,
    reader: Reader,
    mut trace: Trace,
    Path((project_id, snapshot_id, chunk_id)): Path<(String, String, String)>,
    RawQuery(query): RawQuery,
) -> Response {
    let result = async {
        reader
            .check_project(&state, &ctx, "get_chunk", &project_id)
            .await?;
        admit(&state, &reader, &project_id)?;
        let cursor = cursor_param(query.as_deref())?;
        trace.answered = Answered {
            mode: if cursor.is_none() { "open" } else { "more" },
            passages: 1,
            ..Answered::default()
        };
        let key = state.cursor_key().ok_or(Fail::NotReady)?.clone();
        let (actor, channel) = (reader.principal().clone(), reader.channel());
        let project = project_id.clone();
        let base_url = state.site().base_url().to_owned();
        let fixed = state.test_clock();
        let queued = Instant::now();
        let (found, waited) = read(&state, move |conn| {
            let waited = queued.elapsed();
            let now = clock(conn, fixed)?;
            evidence::get_chunk(
                conn,
                &Caller {
                    principal: &actor,
                    project_id: &project,
                    channel,
                    base_url: &base_url,
                    now: &now,
                },
                &ChunkRequest {
                    chunk_id: &chunk_id,
                    snapshot: &snapshot_id,
                    cursor: cursor.as_deref(),
                },
                &key,
            )
            .map(|found| (found, waited))
        })
        .await?;
        trace.spent.add(Step::Queue, waited);
        match found {
            Ok(window) => Ok((StatusCode::OK, Json(ChunkReply::from(window))).into_response()),
            Err(error) => Err(denied(&state, &ctx, &reader, "get_chunk", &project_id, error).await),
        }
    }
    .await;
    finish(
        &state,
        &ctx,
        &reader,
        &project_id,
        "get_chunk",
        trace,
        result,
    )
    .await
}
