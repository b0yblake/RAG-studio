//! The Hub's embedding model (L07-T01): the active model is loaded from the
//! data root at start, checked against the hashes recorded at import, and
//! kept in memory for embedding jobs and queries. A model that is missing,
//! changed or broken leaves the Hub running: searches use keywords and say
//! so, and the operator sees the error code.
//!
//! Models are imported with the console (`rag-hub model import`, while the
//! Hub is stopped); operators list, publish and retire them here. Model
//! files never pass through the API.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use rag_auth::AuthError;
use rag_auth::audit::{self, Event, Outcome};
use rag_core::api::error_code;
use rag_models::engine::ProbeReport;
use rag_models::registry::{self, ModelRow};
use rag_models::{Embedder, ModelError, rerank_registry};
use rag_search::VectorCache;
use rag_store::rusqlite::Transaction;
use serde::Serialize;

use crate::rerankers::{self, RerankerBody, Rerankers, RerankingBody, reranking_body};
use crate::routes::{Auth, Fail, record_denial, respond};
use crate::server::{AppState, Ctx};

/// What the Hub holds for embeddings.
#[derive(Clone, Default)]
pub enum ModelSlot {
    /// No model published (or not looked up yet): keyword search only.
    #[default]
    Off,
    Loading {
        id: String,
    },
    Ready {
        model: Arc<dyn Embedder>,
        /// The probe of the load (absent for an embedder set by a test).
        probe: Option<ProbeReport>,
    },
    /// The active model could not be loaded: keyword search only.
    Failed {
        id: String,
        code: &'static str,
    },
}

/// Counts since the Hub started. Document embeddings are counted apart
/// from query embeddings (L07-T03) and from bytes sent to AI clients.
#[derive(Default)]
pub struct EmbedStats {
    /// Inputs of document chunks sent to the model.
    pub document_embeddings: AtomicU64,
    /// Chunks linked to a vector that already existed in their project.
    pub reused: AtomicU64,
    /// Chunks linked to a vector.
    pub chunks: AtomicU64,
    /// Inputs longer than the token limit (their end was not embedded).
    pub truncated: AtomicU64,
    pub batches: AtomicU64,
    /// Batches dropped because the model changed while they ran.
    pub dropped: AtomicU64,
    /// Search queries embedded (never stored, never counted as documents).
    pub query_embeddings: AtomicU64,
    /// Queries whose embedding failed: those searches ran on keywords.
    pub query_failures: AtomicU64,
}

impl EmbedStats {
    pub fn add(&self, report: &rag_models::jobs::StepReport) {
        let add = |counter: &AtomicU64, n: usize| {
            counter.fetch_add(u64::try_from(n).unwrap_or(u64::MAX), Ordering::Relaxed);
        };
        add(&self.document_embeddings, report.embedded);
        add(&self.reused, report.reused);
        add(&self.chunks, report.chunks);
        add(&self.truncated, report.truncated);
        self.batches.fetch_add(1, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub struct Models {
    dir: OnceLock<PathBuf>,
    slot: RwLock<ModelSlot>,
    /// One publish or retire at a time.
    change: tokio::sync::Mutex<()>,
    /// Wakes the embedding worker (new snapshot, new model).
    wake: tokio::sync::Notify,
    stats: EmbedStats,
    /// Cosine under which a chunk is no vector candidate; `None` means
    /// [`DEFAULT_MIN_SIMILARITY`].
    min_similarity: RwLock<Option<f32>>,
    rerankers: Rerankers,
    vectors: Vectors,
}

/// Memory for the vectors searched lately: some 85,000 passages of 384
/// dimensions, over eight times the pilot library (ADR 0015).
const VECTOR_BYTES: usize = 128 * 1024 * 1024;

struct Vectors(VectorCache);

impl Default for Vectors {
    fn default() -> Self {
        Self(VectorCache::new(VECTOR_BYTES))
    }
}

/// Provisional vector threshold for `multilingual-e5-small`, whose cosines
/// are high even for unrelated text (probe: related 0.91, unrelated 0.81).
/// L07-T04 calibrates it on the dev set and records the value.
pub const DEFAULT_MIN_SIMILARITY: f32 = 0.85;

impl Models {
    /// Vectors kept from earlier searches.
    pub(crate) fn vectors(&self) -> &VectorCache {
        &self.vectors.0
    }

    /// The data root's models folder; set once at start.
    pub fn set_dir(&self, dir: PathBuf) {
        let _ = self.dir.set(dir);
    }

    pub fn dir(&self) -> Option<&PathBuf> {
        self.dir.get()
    }

    pub fn slot(&self) -> ModelSlot {
        self.slot
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set(&self, slot: ModelSlot) {
        let ready = matches!(slot, ModelSlot::Ready { .. });
        *self.slot.write().unwrap_or_else(PoisonError::into_inner) = slot;
        if ready {
            self.wake();
        }
    }

    /// The published model is being loaded: searches use keywords and say so.
    pub fn loading(&self, id: &str) {
        self.set(ModelSlot::Loading { id: id.to_owned() });
    }

    /// Uses `model` for embeddings from now on. The Hub calls it after a
    /// verified load; tests call it with a deterministic embedder. The
    /// embedding worker only stores vectors while the database names the
    /// same model as active.
    pub fn install(&self, model: Arc<dyn Embedder>, probe: Option<ProbeReport>) {
        self.set(ModelSlot::Ready { model, probe });
    }

    /// The model in use, if one is ready.
    pub fn embedder(&self) -> Option<Arc<dyn Embedder>> {
        match self.slot() {
            ModelSlot::Ready { model, .. } => Some(model),
            _ => None,
        }
    }

    /// Asks the embedding worker to look for missing vectors now.
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    pub(crate) fn woken(&self) -> &tokio::sync::Notify {
        &self.wake
    }

    pub fn stats(&self) -> &EmbedStats {
        &self.stats
    }

    pub fn rerankers(&self) -> &Rerankers {
        &self.rerankers
    }

    /// Held while a model or reranker is published or retired.
    pub(crate) async fn one_change(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.change.lock().await
    }

    pub fn min_similarity(&self) -> f32 {
        self.min_similarity
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .unwrap_or(DEFAULT_MIN_SIMILARITY)
    }

    /// Sets the vector threshold (tests, and the value calibrated in T04).
    pub fn set_min_similarity(&self, value: f32) {
        *self
            .min_similarity
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(value);
    }
}

/// Loads the active embedding model, then the active reranker (blocking:
/// hashes every file, builds the ONNX sessions and runs the probes).
/// Called once the store is open.
pub fn load_active(state: &AppState) {
    let reranker = rerankers::find_active(state);
    load_embedder(state);
    if let Some(row) = reranker {
        rerankers::load(state, &row);
    }
}

fn load_embedder(state: &AppState) {
    let models = state.models();
    let (Some(store), Some(dir)) = (state.store(), models.dir().cloned()) else {
        return;
    };
    let active = match registry::read(&store, registry::active) {
        Ok(active) => active,
        Err(error) => {
            tracing::warn!(code = error.code(), %error, "active model unknown; searches use keywords");
            models.set(ModelSlot::Failed {
                id: String::new(),
                code: error.code(),
            });
            return;
        }
    };
    let Some(row) = active else {
        tracing::info!("no embedding model published; searches use keywords");
        models.set(ModelSlot::Off);
        return;
    };
    models.loading(&row.id);
    match registry::load_installed(&dir, &row) {
        Ok(model) => {
            tracing::info!(
                model = %row.id,
                name = %row.name,
                dimensions = model.dimensions(),
                "embedding model loaded"
            );
            let probe = model.probe().clone();
            models.install(Arc::new(model), Some(probe));
        }
        Err(error) => {
            tracing::warn!(
                model = %row.id,
                code = error.code(),
                %error,
                "embedding model failed to load; searches use keywords"
            );
            models.set(ModelSlot::Failed {
                id: row.id,
                code: error.code(),
            });
        }
    }
}
// ------------------------------------------------------------- replies ----

#[derive(Serialize)]
struct ModelBody {
    id: String,
    name: String,
    state: String,
    fingerprint: String,
    dimensions: usize,
    max_tokens: usize,
    pooling: String,
    query_prefix: String,
    passage_prefix: String,
    license: String,
    source: String,
    revision: String,
    runtime_version: String,
    imported_at: String,
    published_at: Option<String>,
    retired_at: Option<String>,
}

impl From<ModelRow> for ModelBody {
    fn from(row: ModelRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            state: row.state,
            fingerprint: row.fingerprint,
            dimensions: row.dimensions,
            max_tokens: row.model.max_tokens,
            pooling: row.model.pooling,
            query_prefix: row.model.query_prefix,
            passage_prefix: row.model.passage_prefix,
            license: row.model.license,
            source: row.model.source,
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
    dimensions: usize,
    related: f32,
    unrelated: f32,
}

/// What the running Hub holds now.
#[derive(Serialize)]
struct LoadedBody {
    /// `off`, `loading`, `ready` or `failed`.
    state: &'static str,
    model_id: Option<String>,
    error_code: Option<&'static str>,
    probe: Option<ProbeBody>,
    /// Search modes the Hub can serve now.
    modes: Vec<&'static str>,
}

fn loaded_body(slot: ModelSlot) -> LoadedBody {
    let keyword_only = vec!["keyword"];
    match slot {
        ModelSlot::Off => LoadedBody {
            state: "off",
            model_id: None,
            error_code: None,
            probe: None,
            modes: keyword_only,
        },
        ModelSlot::Loading { id } => LoadedBody {
            state: "loading",
            model_id: Some(id),
            error_code: None,
            probe: None,
            modes: keyword_only,
        },
        ModelSlot::Ready { model, probe } => LoadedBody {
            state: "ready",
            model_id: Some(model.model_id().to_owned()),
            error_code: None,
            probe: probe.map(|p| ProbeBody {
                dimensions: p.dimensions,
                related: p.related,
                unrelated: p.unrelated,
            }),
            modes: vec!["keyword", "hybrid"],
        },
        ModelSlot::Failed { id, code } => LoadedBody {
            state: "failed",
            model_id: (!id.is_empty()).then_some(id),
            error_code: Some(code),
            probe: None,
            modes: keyword_only,
        },
    }
}

/// Document embedding work since the Hub started.
#[derive(Serialize)]
struct EmbeddingBody {
    document_embeddings: u64,
    reused: u64,
    chunks: u64,
    truncated: u64,
    batches: u64,
    dropped: u64,
    query_embeddings: u64,
    query_failures: u64,
    /// Chunks of active snapshots still without a vector under the model
    /// in use (`null` when no model is ready).
    pending: Option<u64>,
}

fn embedding_body(stats: &EmbedStats, pending: Option<u64>) -> EmbeddingBody {
    let get = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
    EmbeddingBody {
        document_embeddings: get(&stats.document_embeddings),
        reused: get(&stats.reused),
        chunks: get(&stats.chunks),
        truncated: get(&stats.truncated),
        batches: get(&stats.batches),
        dropped: get(&stats.dropped),
        query_embeddings: get(&stats.query_embeddings),
        query_failures: get(&stats.query_failures),
        pending,
    }
}

#[derive(Serialize)]
struct ModelsReply {
    models: Vec<ModelBody>,
    loaded: LoadedBody,
    embedding: EmbeddingBody,
    rerankers: Vec<RerankerBody>,
    reranking: RerankingBody,
}

#[derive(Serialize)]
struct ModelReply {
    model: ModelBody,
    loaded: LoadedBody,
}

// ------------------------------------------------------------ handlers ----

pub(crate) enum ModelFail {
    Fail(Fail),
    Model(ModelError),
}

impl From<Fail> for ModelFail {
    fn from(fail: Fail) -> Self {
        Self::Fail(fail)
    }
}

impl From<ModelError> for ModelFail {
    fn from(error: ModelError) -> Self {
        Self::Model(error)
    }
}

fn model_error(ctx: &Ctx, error: &ModelError) -> Response {
    let status = match error {
        ModelError::NotFound(_) => StatusCode::NOT_FOUND,
        ModelError::WrongState { .. } => StatusCode::CONFLICT,
        ModelError::Store(_) => StatusCode::SERVICE_UNAVAILABLE,
        ModelError::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
        _ => StatusCode::UNPROCESSABLE_ENTITY,
    };
    if status.is_server_error() {
        tracing::warn!(request_id = %ctx.request_id, code = error.code(), %error, "model request failed");
        return ctx.error(status, error_code::UNAVAILABLE, "the Hub cannot answer now");
    }
    ctx.error(status, error.code(), &error.to_string())
}

pub(crate) fn finish(ctx: &Ctx, result: Result<Response, ModelFail>) -> Response {
    match result {
        Ok(response) => response,
        Err(ModelFail::Fail(fail)) => respond(ctx, Err(fail)),
        Err(ModelFail::Model(error)) => model_error(ctx, &error),
    }
}

pub(crate) async fn require_operator(
    state: &AppState,
    ctx: &Ctx,
    auth: &Auth,
    action: &'static str,
) -> Result<(), ModelFail> {
    if auth.0.principal.hub_operator {
        return Ok(());
    }
    record_denial(
        state,
        ctx,
        Some(&auth.0.principal),
        action,
        None,
        "operator_required",
    )
    .await;
    Err(Fail::Auth(AuthError::Forbidden("operator_required")).into())
}

pub(crate) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ModelError> + Send + 'static,
) -> Result<T, ModelFail> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|error| ModelFail::Fail(Fail::Store(error.to_string())))?
        .map_err(ModelFail::Model)
}

/// One registry change and its audit record, in one transaction. `f` gets
/// the id and the user making the change.
pub(crate) async fn changed<T: Send + 'static>(
    state: &AppState,
    ctx: &Ctx,
    auth: &Auth,
    action: &'static str,
    id: &str,
    f: impl FnOnce(&Transaction<'_>, &str, Option<&str>) -> Result<T, ModelError> + Send + 'static,
) -> Result<T, ModelFail> {
    let store = state.store().ok_or(Fail::NotReady)?;
    let (actor, request_id, id) = (
        auth.0.principal.clone(),
        ctx.request_id.clone(),
        id.to_owned(),
    );
    blocking(move || {
        registry::change(&store, move |tx| {
            let changed = f(tx, &id, Some(&actor.user_id))?;
            audit::record(
                tx,
                &Event {
                    request_id: Some(&request_id),
                    actor: Some(&actor),
                    action,
                    object_id: Some(&id),
                    ..Event::default()
                },
                Outcome::Ok,
            )?;
            Ok(changed)
        })
    })
    .await
}

pub(crate) async fn list_models(State(state): State<AppState>, ctx: Ctx, auth: Auth) -> Response {
    let result = async {
        require_operator(&state, &ctx, &auth, "model.list").await?;
        let store = state.store().ok_or(Fail::NotReady)?;
        let slot = state.models().slot();
        let in_use = match &slot {
            ModelSlot::Ready { model, .. } => Some(model.model_id().to_owned()),
            _ => None,
        };
        let (rows, pending, rerankers) = blocking(move || {
            registry::read(&store, |conn| {
                let pending = match &in_use {
                    Some(id) => Some(rag_models::jobs::pending(conn, id)?),
                    None => None,
                };
                Ok((registry::list(conn)?, pending, rerank_registry::list(conn)?))
            })
        })
        .await?;
        Ok(Json(ModelsReply {
            models: rows.into_iter().map(ModelBody::from).collect(),
            loaded: loaded_body(slot),
            embedding: embedding_body(state.models().stats(), pending),
            rerankers: rerankers.into_iter().map(RerankerBody::from).collect(),
            reranking: reranking_body(state.models().rerankers()),
        })
        .into_response())
    }
    .await;
    finish(&ctx, result)
}

/// Loads the model from the data root first (hashes, runtime, probe); only
/// a model that loads is published, and it replaces the running one.
pub(crate) async fn publish_model(
    State(state): State<AppState>,
    ctx: Ctx,
    auth: Auth,
    Path(model_id): Path<String>,
) -> Response {
    let result = async {
        require_operator(&state, &ctx, &auth, "model.publish").await?;
        let _one = state.models().change.lock().await;
        let store = state.store().ok_or(Fail::NotReady)?;
        let dir = state.models().dir().cloned().ok_or(Fail::NotReady)?;
        let row = {
            let (store, id) = (Arc::clone(&store), model_id.clone());
            blocking(move || registry::read(&store, |conn| registry::get(conn, &id))).await?
        }
        .ok_or_else(|| ModelError::NotFound(model_id.clone()))?;
        let loaded = match state.models().slot() {
            ModelSlot::Ready { model, probe } if model.model_id() == row.id => (model, probe),
            _ => {
                let candidate = row.clone();
                match blocking(move || registry::load_installed(&dir, &candidate)).await {
                    Ok(model) => {
                        let probe = model.probe().clone();
                        (Arc::new(model) as Arc<dyn Embedder>, Some(probe))
                    }
                    Err(fail) => {
                        if let ModelFail::Model(error) = &fail {
                            audit_model(
                                &state,
                                &ctx,
                                &auth,
                                "model.publish",
                                &row.id,
                                Outcome::Error,
                                Some(error.code()),
                            )
                            .await;
                        }
                        return Err(fail);
                    }
                }
            }
        };
        let published = changed(
            &state,
            &ctx,
            &auth,
            "model.publish",
            &row.id,
            registry::publish,
        )
        .await?;
        state.models().install(loaded.0, loaded.1);
        tracing::info!(model = %published.id, "embedding model published");
        Ok(Json(ModelReply {
            model: published.into(),
            loaded: loaded_body(state.models().slot()),
        })
        .into_response())
    }
    .await;
    finish(&ctx, result)
}

/// Takes the model out of use; searches use keywords until another model
/// is published.
pub(crate) async fn retire_model(
    State(state): State<AppState>,
    ctx: Ctx,
    auth: Auth,
    Path(model_id): Path<String>,
) -> Response {
    let result = async {
        require_operator(&state, &ctx, &auth, "model.retire").await?;
        let _one = state.models().change.lock().await;
        let retired = changed(
            &state,
            &ctx,
            &auth,
            "model.retire",
            &model_id,
            |tx, id, _| registry::retire(tx, id),
        )
        .await?;
        let held = match state.models().slot() {
            ModelSlot::Ready { model, .. } => Some(model.model_id().to_owned()),
            ModelSlot::Loading { id } | ModelSlot::Failed { id, .. } => Some(id),
            ModelSlot::Off => None,
        };
        if held.as_deref() == Some(retired.id.as_str()) {
            state.models().set(ModelSlot::Off);
        }
        tracing::info!(model = %retired.id, "embedding model retired");
        Ok(Json(ModelReply {
            model: retired.into(),
            loaded: loaded_body(state.models().slot()),
        })
        .into_response())
    }
    .await;
    finish(&ctx, result)
}

pub(crate) async fn audit_model(
    state: &AppState,
    ctx: &Ctx,
    auth: &Auth,
    action: &'static str,
    model_id: &str,
    outcome: Outcome,
    reason: Option<&'static str>,
) {
    let (actor, request_id, id) = (
        auth.0.principal.clone(),
        ctx.request_id.clone(),
        model_id.to_owned(),
    );
    let written = crate::routes::write(state, move |tx| {
        audit::record(
            tx,
            &Event {
                request_id: Some(&request_id),
                actor: Some(&actor),
                action,
                object_id: Some(&id),
                reason,
                ..Event::default()
            },
            outcome,
        )
    })
    .await;
    if written.is_err() {
        tracing::warn!(request_id = %ctx.request_id, action, "model event could not be audited");
    }
}
