//! Reading the index over what the caller may read now (L03-T03, L03-T05,
//! L05-T03; PLAN 4.2): `POST P/search`, `GET P/status` and
//! `GET P/snapshots/{snapshot}/chunks/{chunk}`. Web and REST sessions use
//! the internal channel; a device credential reads only its binding's
//! project, on its binding's channel ([`Reader`]). The JSON is
//! [`rag_search::wire`], shared with MCP from L06.
//!
//! The query travels in the body, never in the URL, and is neither logged
//! nor audited; chunk text is never logged. Only denials are audited,
//! without the query or the chunk.

use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use rag_auth::AuthError;
use rag_search::evidence::{self, ChunkRequest};
use rag_search::service::{self, Reranking, SearchRequest, Vectors};
use rag_search::wire::{ChunkReply, SearchReply, StatusReply};
use rag_search::{Caller, SearchError};
use serde::Deserialize;

use crate::device_routes::Reader;
use crate::routes::{ApiJson, Fail, clock, denial_reason, read, respond};
use crate::server::{AppState, Ctx};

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
    Path(project_id): Path<String>,
    ApiJson(body): ApiJson<SearchBody>,
) -> Response {
    let result = async {
        reader
            .check_project(&state, &ctx, "search", &project_id)
            .await?;
        let (actor, channel) = (reader.principal().clone(), reader.channel());
        let project = project_id.clone();
        let base_url = state.site().base_url().to_owned();
        let fixed = state.test_clock();
        let found = read(&state, move |conn| {
            let now = clock(conn, fixed)?;
            service::search(
                conn,
                &actor,
                &project,
                channel,
                &SearchRequest {
                    query: &body.query,
                    k: body.k,
                    mode: body.mode.as_deref(),
                    kind: body.kind.as_deref(),
                    // The Hub has no model yet.
                    vectors: Vectors::Off,
                    eval_modes: false,
                    min_coverage: None,
                    reranking: Reranking::Off,
                },
                &base_url,
                &now,
            )
        })
        .await?;
        match found {
            Ok(found) => Ok((StatusCode::OK, Json(SearchReply::from(found))).into_response()),
            Err(error) => Err(denied(&state, &ctx, &reader, "search", &project_id, error).await),
        }
    }
    .await;
    respond(&ctx, result)
}

pub(crate) async fn status(
    State(state): State<AppState>,
    ctx: Ctx,
    reader: Reader,
    Path(project_id): Path<String>,
) -> Response {
    let result = async {
        reader
            .check_project(&state, &ctx, "status", &project_id)
            .await?;
        let (actor, channel) = (reader.principal().clone(), reader.channel());
        let project = project_id.clone();
        let base_url = state.site().base_url().to_owned();
        let fixed = state.test_clock();
        let found = read(&state, move |conn| {
            let now = clock(conn, fixed)?;
            evidence::status(
                conn,
                &Caller {
                    principal: &actor,
                    project_id: &project,
                    channel,
                    base_url: &base_url,
                    now: &now,
                },
            )
        })
        .await?;
        match found {
            Ok(found) => Ok((StatusCode::OK, Json(StatusReply::from(found))).into_response()),
            Err(error) => Err(denied(&state, &ctx, &reader, "status", &project_id, error).await),
        }
    }
    .await;
    respond(&ctx, result)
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
    Path((project_id, snapshot_id, chunk_id)): Path<(String, String, String)>,
    RawQuery(query): RawQuery,
) -> Response {
    let result = async {
        reader
            .check_project(&state, &ctx, "get_chunk", &project_id)
            .await?;
        let cursor = cursor_param(query.as_deref())?;
        let key = state.cursor_key().ok_or(Fail::NotReady)?.clone();
        let (actor, channel) = (reader.principal().clone(), reader.channel());
        let project = project_id.clone();
        let base_url = state.site().base_url().to_owned();
        let fixed = state.test_clock();
        let found = read(&state, move |conn| {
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
        })
        .await?;
        match found {
            Ok(window) => Ok((StatusCode::OK, Json(ChunkReply::from(window))).into_response()),
            Err(error) => Err(denied(&state, &ctx, &reader, "get_chunk", &project_id, error).await),
        }
    }
    .await;
    respond(&ctx, result)
}
