//! The Hub's reranker (L07-T04, ADR 0010): loaded from the data root at
//! start after the embedding model, checked like it, and optional. While it
//! is missing, loading or broken, hybrid searches keep the fused order and
//! say so. Imported with the console (`rag-hub reranker import`, while the
//! Hub is stopped); operators publish and retire it here.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Json, Response};
use rag_auth::audit::Outcome;
use rag_models::rerank::RerankProbe;
use rag_models::rerank_registry::{self, RerankRow};
use rag_models::{ModelError, Scorer, registry};
use serde::Serialize;

use crate::models::{ModelFail, audit_model, blocking, changed, finish, require_operator};
use crate::rerank::{BUDGET, NoScores, Reranker};
use crate::routes::{Auth, Fail};
use crate::server::{AppState, Ctx};

/// What the Hub holds for reranking.
#[derive(Clone, Default)]
pub enum RerankSlot {
    /// No reranker published: the fused order is the answer, no warning.
    #[default]
    Off,
    Loading {
        id: String,
    },
    Ready {
        reranker: Arc<Reranker>,
        /// The probe of the load (absent for a scorer set by a test).
        probe: Option<RerankProbe>,
    },
    /// The active reranker could not be loaded.
    Failed {
        id: String,
        code: &'static str,
    },
}

impl RerankSlot {
    fn id(&self) -> Option<String> {
        match self {
            Self::Off => None,
            Self::Loading { id } | Self::Failed { id, .. } => (!id.is_empty()).then(|| id.clone()),
            Self::Ready { reranker, .. } => Some(reranker.scorer().model_id().to_owned()),
        }
    }
}

/// Counts since the Hub started.
#[derive(Default)]
pub struct RerankStats {
    /// Questions scored in time.
    pub questions: AtomicU64,
    pub timeouts: AtomicU64,
    pub busy: AtomicU64,
    pub failures: AtomicU64,
}

impl RerankStats {
    pub fn count<T>(&self, outcome: &Result<T, NoScores>) {
        let counter = match outcome {
            Ok(_) => &self.questions,
            Err(NoScores::Late) => &self.timeouts,
            Err(NoScores::Busy) => &self.busy,
            Err(NoScores::Failed) => &self.failures,
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub struct Rerankers {
    slot: RwLock<RerankSlot>,
    stats: RerankStats,
    /// `None` means [`BUDGET`].
    budget: RwLock<Option<Duration>>,
}

impl Rerankers {
    pub fn slot(&self) -> RerankSlot {
        self.slot
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set(&self, slot: RerankSlot) {
        *self.slot.write().unwrap_or_else(PoisonError::into_inner) = slot;
    }

    /// Uses `scorer` from now on. The Hub calls it after a verified load;
    /// tests call it with a deterministic scorer.
    pub fn install(&self, scorer: Arc<dyn Scorer>, probe: Option<RerankProbe>) {
        let id = scorer.model_id().to_owned();
        self.set(match Reranker::start(scorer) {
            Ok(reranker) => RerankSlot::Ready {
                reranker: Arc::new(reranker),
                probe,
            },
            Err(error) => {
                tracing::error!(%error, "cannot start the reranking thread");
                RerankSlot::Failed {
                    id,
                    code: "rerank_thread",
                }
            }
        });
    }

    pub fn stats(&self) -> &RerankStats {
        &self.stats
    }

    pub fn budget(&self) -> Duration {
        self.budget
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .unwrap_or(BUDGET)
    }

    /// Another time budget (tests).
    pub fn set_budget(&self, budget: Duration) {
        *self.budget.write().unwrap_or_else(PoisonError::into_inner) = Some(budget);
    }

    /// Stops the reranking thread and waits for it (blocking); the Hub
    /// calls it once no request is left.
    pub fn close(&self) {
        let slot = std::mem::take(&mut *self.slot.write().unwrap_or_else(PoisonError::into_inner));
        if let RerankSlot::Ready { reranker, .. } = slot {
            reranker.close();
        }
    }
}

/// Looks up the active reranker before the slow loads begin, so that no
/// search in between answers as if there were none.
pub(crate) fn find_active(state: &AppState) -> Option<RerankRow> {
    let store = state.store()?;
    match registry::read(&store, rerank_registry::active) {
        Ok(Some(row)) => {
            state
                .models()
                .rerankers()
                .set(RerankSlot::Loading { id: row.id.clone() });
            Some(row)
        }
        Ok(None) => None,
        Err(error) => {
            tracing::warn!(code = error.code(), %error, "active reranker unknown; fused order kept");
            state.models().rerankers().set(RerankSlot::Failed {
                id: String::new(),
                code: error.code(),
            });
            None
        }
    }
}

/// Loads the reranker found by [`find_active`] (blocking: hashes, session,
/// reference scores).
pub(crate) fn load(state: &AppState, row: &RerankRow) {
    let Some(dir) = state.models().dir() else {
        return;
    };
    match rerank_registry::load_installed(dir, row) {
        Ok(model) => {
            tracing::info!(reranker = %row.id, name = %row.name, "reranker loaded");
            let probe = model.probe();
            state
                .models()
                .rerankers()
                .install(Arc::new(model), Some(probe));
        }
        Err(error) => {
            tracing::warn!(
                reranker = %row.id,
                code = error.code(),
                %error,
                "reranker failed to load; fused order kept"
            );
            state.models().rerankers().set(RerankSlot::Failed {
                id: row.id.clone(),
                code: error.code(),
            });
        }
    }
}

// ------------------------------------------------------------- replies ----

#[derive(Serialize)]
pub(crate) struct RerankerBody {
    id: String,
    name: String,
    state: String,
    max_tokens: usize,
    min_best: f32,
    min_each: f32,
    license: String,
    source: String,
    base_model: String,
    revision: String,
    runtime_version: String,
    imported_at: String,
    published_at: Option<String>,
    retired_at: Option<String>,
}

impl From<RerankRow> for RerankerBody {
    fn from(row: RerankRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            state: row.state,
            max_tokens: row.model.max_tokens,
            min_best: row.model.min_best,
            min_each: row.model.min_each,
            license: row.model.license,
            source: row.model.source,
            base_model: row.model.base_model,
            revision: row.model.revision,
            runtime_version: row.runtime.version,
            imported_at: row.imported_at,
            published_at: row.published_at,
            retired_at: row.retired_at,
        }
    }
}

#[derive(Serialize)]
struct ProbeBody {
    pairs: usize,
    worst_difference: f32,
}

/// What the running Hub does about reranking now.
#[derive(Serialize)]
pub(crate) struct RerankingBody {
    /// `off`, `loading`, `ready` or `failed`.
    state: &'static str,
    reranker_id: Option<String>,
    error_code: Option<&'static str>,
    probe: Option<ProbeBody>,
    budget_ms: u64,
    questions: u64,
    timeouts: u64,
    busy: u64,
    failures: u64,
}

pub(crate) fn reranking_body(rerankers: &Rerankers) -> RerankingBody {
    let slot = rerankers.slot();
    let (state, error_code, probe) = match &slot {
        RerankSlot::Off => ("off", None, None),
        RerankSlot::Loading { .. } => ("loading", None, None),
        RerankSlot::Ready { probe, .. } => ("ready", None, *probe),
        RerankSlot::Failed { code, .. } => ("failed", Some(*code), None),
    };
    let get = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
    let stats = rerankers.stats();
    RerankingBody {
        state,
        reranker_id: slot.id(),
        error_code,
        probe: probe.map(|p| ProbeBody {
            pairs: p.pairs,
            worst_difference: p.worst_difference,
        }),
        budget_ms: u64::try_from(rerankers.budget().as_millis()).unwrap_or(u64::MAX),
        questions: get(&stats.questions),
        timeouts: get(&stats.timeouts),
        busy: get(&stats.busy),
        failures: get(&stats.failures),
    }
}

#[derive(Serialize)]
struct RerankerReply {
    reranker: RerankerBody,
    reranking: RerankingBody,
}

fn reply(state: &AppState, row: RerankRow) -> Response {
    Json(RerankerReply {
        reranker: row.into(),
        reranking: reranking_body(state.models().rerankers()),
    })
    .into_response()
}

// ------------------------------------------------------------ handlers ----

/// Loads the reranker from the data root first; only one that loads and
/// gives the published scores is published.
pub(crate) async fn publish_reranker(
    State(state): State<AppState>,
    ctx: Ctx,
    auth: Auth,
    Path(reranker_id): Path<String>,
) -> Response {
    const ACTION: &str = "reranker.publish";
    let result = async {
        require_operator(&state, &ctx, &auth, ACTION).await?;
        let _one = state.models().one_change().await;
        let store = state.store().ok_or(Fail::NotReady)?;
        let dir = state.models().dir().cloned().ok_or(Fail::NotReady)?;
        let row = {
            let (store, id) = (Arc::clone(&store), reranker_id.clone());
            blocking(move || registry::read(&store, |conn| rerank_registry::get(conn, &id))).await?
        }
        .ok_or_else(|| ModelError::NotFound(reranker_id.clone()))?;
        let rerankers = state.models().rerankers();
        let in_use = matches!(rerankers.slot(), RerankSlot::Ready { .. })
            && rerankers.slot().id().as_deref() == Some(&row.id);
        let loaded = if in_use {
            None
        } else {
            let candidate = row.clone();
            match blocking(move || rerank_registry::load_installed(&dir, &candidate)).await {
                Ok(model) => Some(model),
                Err(fail) => {
                    if let ModelFail::Model(error) = &fail {
                        let reason = Some(error.code());
                        audit_model(&state, &ctx, &auth, ACTION, &row.id, Outcome::Error, reason)
                            .await;
                    }
                    return Err(fail);
                }
            }
        };
        let published = changed(&state, &ctx, &auth, ACTION, &row.id, |tx, id, by| {
            rerank_registry::publish(tx, id, by)
        })
        .await?;
        if let Some(model) = loaded {
            let probe = model.probe();
            rerankers.install(Arc::new(model), Some(probe));
        }
        tracing::info!(reranker = %published.id, "reranker published");
        Ok(reply(&state, published))
    }
    .await;
    finish(&ctx, result)
}

/// Takes the reranker out of use; hybrid searches keep the fused order.
pub(crate) async fn retire_reranker(
    State(state): State<AppState>,
    ctx: Ctx,
    auth: Auth,
    Path(reranker_id): Path<String>,
) -> Response {
    const ACTION: &str = "reranker.retire";
    let result = async {
        require_operator(&state, &ctx, &auth, ACTION).await?;
        let _one = state.models().one_change().await;
        let retired = changed(&state, &ctx, &auth, ACTION, &reranker_id, |tx, id, _| {
            rerank_registry::retire(tx, id)
        })
        .await?;
        let rerankers = state.models().rerankers();
        if rerankers.slot().id().as_deref() == Some(&retired.id) {
            rerankers.set(RerankSlot::Off);
        }
        tracing::info!(reranker = %retired.id, "reranker retired");
        Ok(reply(&state, retired))
    }
    .await;
    finish(&ctx, result)
}
