//! `GET P/measurements` (L13-T01): where the time of the project's reads
//! went and how they ended, for its admins. Counts and times only; never
//! for an AI. The Web page shows this reply as it is, and the bench report
//! (`scripts/bench.ps1`) keeps the same rows.

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Json, Response};
use rag_documents::sync;
use serde::Serialize;

use crate::docs_routes::denied;
use crate::measure::{AnswerRow, FailureRow, RECENT};
use crate::models::ModelSlot;
use crate::rerankers::RerankSlot;
use crate::routes::{Auth, read, respond};
use crate::server::{AppState, Ctx};

/// `off`, `loading` (cold), `ready` (warm) or `failed`.
#[derive(Serialize)]
struct ModelsNow {
    embedding: &'static str,
    reranker: &'static str,
}

#[derive(Serialize)]
struct MeasurementsReply {
    /// The figures start again with the Hub.
    counted_seconds: u64,
    /// The times are of at most this many answers per row, the latest.
    recent: usize,
    models: ModelsNow,
    answers: Vec<AnswerRow>,
    failures: Vec<FailureRow>,
}

fn models_now(state: &AppState) -> ModelsNow {
    ModelsNow {
        embedding: match state.models().slot() {
            ModelSlot::Off => "off",
            ModelSlot::Loading { .. } => "loading",
            ModelSlot::Ready { .. } => "ready",
            ModelSlot::Failed { .. } => "failed",
        },
        reranker: match state.models().rerankers().slot() {
            RerankSlot::Off => "off",
            RerankSlot::Loading { .. } => "loading",
            RerankSlot::Ready { .. } => "ready",
            RerankSlot::Failed { .. } => "failed",
        },
    }
}

pub(crate) async fn measurements(
    State(state): State<AppState>,
    ctx: Ctx,
    Auth(session): Auth,
    Path(project_id): Path<String>,
) -> Response {
    let result = async {
        let (actor, project) = (session.principal.clone(), project_id.clone());
        let allowed = read(&state, move |conn| sync::may_manage(conn, &actor, &project)).await?;
        if let Err(error) = allowed {
            let action = "measurements.view";
            return Err(denied(&state, &ctx, &session, action, &project_id, error).await);
        }
        let (answers, failures) = state.measures().of_project(&project_id);
        Ok(Json(MeasurementsReply {
            counted_seconds: state.usage().seconds(),
            recent: RECENT,
            models: models_now(&state),
            answers,
            failures,
        })
        .into_response())
    }
    .await;
    respond(&ctx, result)
}
