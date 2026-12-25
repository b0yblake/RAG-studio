//! The project's index for its admins (L08-T01, PLAN 4.2): what each run
//! did, what the project serves now, what reading it cost, and a request to
//! sync. Never for an AI: a device credential gets `session_required`, and
//! readers and editors get 403.

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Json, Response};
use rag_core::api;
use rag_documents::sync;
use rag_index::runs::RunView;
use serde::Serialize;

use crate::docs_routes::{accepted, denied, idempotency_key};
use crate::routes::{Auth, read, respond, write};
use crate::server::{AppState, Ctx};
use crate::usage::ToolReads;

/// Runs listed, newest first.
const RUNS_LISTED: usize = 50;

#[derive(Serialize)]
struct ChunkCountsBody {
    total: i64,
    new: i64,
    reused: i64,
    removed: i64,
}

#[derive(Serialize)]
struct VectorCountsBody {
    created: i64,
    reused: i64,
    failures: i64,
    error_code: Option<String>,
}

#[derive(Serialize)]
struct RunBody {
    id: String,
    kind: String,
    state: String,
    error_code: Option<String>,
    document_id: Option<String>,
    path: Option<String>,
    model_id: Option<String>,
    snapshot_id: Option<String>,
    chunks: ChunkCountsBody,
    vectors: VectorCountsBody,
    created_at: String,
    updated_at: String,
}

impl From<RunView> for RunBody {
    fn from(run: RunView) -> Self {
        Self {
            id: run.id,
            kind: run.kind,
            state: run.state,
            error_code: run.error_code,
            document_id: run.document_id,
            path: run.path,
            model_id: run.model_id,
            snapshot_id: run.snapshot_id,
            chunks: ChunkCountsBody {
                total: run.chunks.total,
                new: run.chunks.new,
                reused: run.chunks.reused,
                removed: run.chunks.removed,
            },
            vectors: VectorCountsBody {
                created: run.vectors.created,
                reused: run.vectors.reused,
                failures: run.vectors.failures,
                error_code: run.vectors.error_code,
            },
            created_at: run.created_at,
            updated_at: run.updated_at,
        }
    }
}

#[derive(Serialize)]
struct RunReply {
    run: RunBody,
}

/// The whole project as it is served now, whatever the last run covered.
#[derive(Serialize)]
struct IndexBody {
    snapshot_id: Option<String>,
    activated_at: Option<String>,
    documents: i64,
    chunks: i64,
    /// Chunks without a vector yet; `null` when no model is published.
    vectors_pending: Option<i64>,
    jobs_pending: i64,
    /// The sync that is running, if any.
    sync_job_id: Option<String>,
}

#[derive(Serialize)]
struct UsageBody {
    /// The totals start again with the Hub.
    counted_seconds: u64,
    tools: Vec<ToolReads>,
}

#[derive(Serialize)]
struct RunsReply {
    index: IndexBody,
    runs: Vec<RunBody>,
    usage: UsageBody,
}

/// `GET P/index-runs`.
pub(crate) async fn list_runs(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(project_id): Path<String>,
) -> Response {
    let result = async {
        let (actor, project) = (session.principal.clone(), project_id.clone());
        match read(&state, move |conn| {
            sync::overview(conn, &actor, &project, RUNS_LISTED)
        })
        .await?
        {
            Ok(index) => Ok(Json(RunsReply {
                index: IndexBody {
                    snapshot_id: index.snapshot_id,
                    activated_at: index.activated_at,
                    documents: index.documents,
                    chunks: index.chunks,
                    vectors_pending: index.vectors_pending,
                    jobs_pending: index.jobs_pending,
                    sync_job_id: index.sync_job_id,
                },
                runs: index.runs.into_iter().map(RunBody::from).collect(),
                usage: UsageBody {
                    counted_seconds: state.usage().seconds(),
                    tools: state.usage().of_project(&project_id),
                },
            })
            .into_response()),
            Err(error) => {
                Err(denied(&state, &ctx, &session, "index.view", &project_id, error).await)
            }
        }
    }
    .await;
    respond(&ctx, result)
}

/// `GET P/index-runs/{job_id}`.
pub(crate) async fn get_run(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path((project_id, job_id)): Path<(String, String)>,
) -> Response {
    let result = async {
        let (actor, project) = (session.principal.clone(), project_id.clone());
        match read(&state, move |conn| {
            sync::get_run(conn, &actor, &project, &job_id)
        })
        .await?
        {
            Ok(run) => Ok(Json(RunReply { run: run.into() }).into_response()),
            Err(error) => {
                Err(denied(&state, &ctx, &session, "index.view", &project_id, error).await)
            }
        }
    }
    .await;
    respond(&ctx, result)
}

/// `POST P/index-runs`: 202 with the job, `Idempotency-Key` required. Syncs
/// what is already published; it never publishes a draft.
pub(crate) async fn sync(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(project_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let result = async {
        let (actor, request_id) = (session.principal.clone(), ctx.request_id.clone());
        let (project, key) = (project_id.clone(), idempotency_key(&headers));
        let job = write(&state, move |tx| {
            sync::request_sync(tx, &actor, &project, key.as_deref(), Some(&request_id))
        })
        .await??;
        state.wake_worker();
        Ok(accepted(
            api::INDEX_RUN_PATH,
            &project_id,
            job.job,
            job.replayed,
        ))
    }
    .await;
    respond(&ctx, result)
}
