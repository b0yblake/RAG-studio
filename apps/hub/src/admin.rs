//! Local console administration. Runs only while the Hub is stopped: it
//! takes the data root lock, which proves exclusive local access. There is
//! no default account and no default password (L02-T02). Embedding models
//! are imported here too (L07-T01): the files stay local and are checked
//! before anything is recorded. Rerankers too (L07-T04).

use rag_auth::AuthError;
use rag_auth::accounts::{self, UserView};
use rag_core::data_root::DataRoot;
use rag_models::ModelError;
use rag_models::registry::{self, ModelRow, Preview, Source};
use rag_models::rerank_registry::{self, RerankPreview, RerankRow, RerankSource};
use rag_search::service::RERANK_CANDIDATES;
use rag_store::{DataRootLock, Store, StoreError};

use crate::runtime::{WRITER_STOP_TIMEOUT, exit_code};

#[derive(Debug, thiserror::Error)]
pub enum AdminError {
    #[error("the Hub (or another admin command) holds this data root; stop it first")]
    Locked,
    #[error("store: {0}")]
    Store(StoreError),
    #[error("rejected: {0}")]
    Rejected(AuthError),
    #[error("model: {0} ({code})", code = .0.code())]
    Model(ModelError),
}

impl AdminError {
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Locked => exit_code::DATA_ROOT_LOCKED,
            Self::Store(_) => exit_code::FAILURE,
            Self::Rejected(_) => exit_code::USAGE,
            Self::Model(ModelError::NotFound(_) | ModelError::WrongState { .. }) => {
                exit_code::USAGE
            }
            Self::Model(_) => exit_code::FAILURE,
        }
    }
}

impl From<ModelError> for AdminError {
    fn from(error: ModelError) -> Self {
        Self::Model(error)
    }
}

impl From<StoreError> for AdminError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::DataRootLocked => Self::Locked,
            other => Self::Store(other),
        }
    }
}

/// Creates an active Hub operator. The password must meet the policy; only
/// its Argon2id hash is stored.
pub fn create_operator(
    root: &DataRoot,
    login: &str,
    display_name: &str,
    password: &str,
) -> Result<UserView, AdminError> {
    let lock = DataRootLock::acquire(root)?;
    let store = Store::open(root, &lock)?;
    let phc = accounts::prepare_password(login, password).map_err(AdminError::Rejected)?;
    let (login, display_name) = (login.to_owned(), display_name.to_owned());
    let created = store.write(move |tx| {
        Ok(accounts::bootstrap_operator(
            tx,
            &login,
            &display_name,
            &phc,
        )?)
    })?;
    store.shutdown(WRITER_STOP_TIMEOUT)?;
    drop(lock);
    created.map_err(AdminError::Rejected)
}

/// Gives an existing account a new password, for a person whose password a
/// restore could not vouch for or an operator who forgot it.
pub fn set_password(root: &DataRoot, login: &str, password: &str) -> Result<(), AdminError> {
    let lock = DataRootLock::acquire(root)?;
    let store = Store::open(root, &lock)?;
    let phc = accounts::prepare_password(login, password).map_err(AdminError::Rejected)?;
    let login = login.to_owned();
    let changed = store.write(move |tx| Ok(rag_auth::restored::set_password(tx, &login, &phc)?))?;
    store.shutdown(WRITER_STOP_TIMEOUT)?;
    drop(lock);
    changed.map_err(AdminError::Rejected)
}

/// Result of `rag-hub model import`.
#[derive(Debug)]
pub struct ImportReport {
    pub preview: Preview,
    /// The recorded row when `--apply` was given; `None` for a preview.
    pub recorded: Option<ModelRow>,
}

/// Checks a model brought as local files: every hash, the runtime, the
/// session and the probe. Without `apply` nothing is written. With
/// `apply` (Hub stopped) the files are copied under the data root, checked
/// again and recorded as `verified`; publishing is a separate step.
pub fn model_import(
    root: &DataRoot,
    source: &Source,
    apply: bool,
) -> Result<ImportReport, AdminError> {
    if !apply {
        let (preview, _) = registry::preview(source)?;
        return Ok(ImportReport {
            preview,
            recorded: None,
        });
    }
    let lock = DataRootLock::acquire(root)?;
    let store = Store::open(root, &lock)?;
    let (preview, loaded) = registry::preview(source)?;
    drop(loaded);
    registry::install(&root.models_dir(), source)?;
    let row = {
        let preview = preview.clone();
        registry::change(&store, move |tx| {
            registry::record_import(tx, &preview, None)
        })?
    };
    store.shutdown(WRITER_STOP_TIMEOUT)?;
    drop(lock);
    Ok(ImportReport {
        preview,
        recorded: Some(row),
    })
}

/// Publishes an imported model after loading it from the data root (hashes
/// recorded at import, runtime, probe). The previous active model retires.
pub fn model_publish(root: &DataRoot, id: &str) -> Result<ModelRow, AdminError> {
    let lock = DataRootLock::acquire(root)?;
    let store = Store::open(root, &lock)?;
    let wanted = id.to_owned();
    let row = registry::read(&store, |conn| registry::get(conn, &wanted))?
        .ok_or_else(|| ModelError::NotFound(id.to_owned()))?;
    drop(registry::load_installed(&root.models_dir(), &row)?);
    let id = row.id.clone();
    let published = registry::change(&store, move |tx| registry::publish(tx, &id, None))?;
    store.shutdown(WRITER_STOP_TIMEOUT)?;
    drop(lock);
    Ok(published)
}

pub fn model_retire(root: &DataRoot, id: &str) -> Result<ModelRow, AdminError> {
    let lock = DataRootLock::acquire(root)?;
    let store = Store::open(root, &lock)?;
    let id = id.to_owned();
    let retired = registry::change(&store, move |tx| registry::retire(tx, &id))?;
    store.shutdown(WRITER_STOP_TIMEOUT)?;
    drop(lock);
    Ok(retired)
}

pub fn model_list(root: &DataRoot) -> Result<Vec<ModelRow>, AdminError> {
    let lock = DataRootLock::acquire(root)?;
    let store = Store::open(root, &lock)?;
    let rows = registry::read(&store, registry::list)?;
    store.shutdown(WRITER_STOP_TIMEOUT)?;
    drop(lock);
    Ok(rows)
}

/// Result of `rag-hub reranker import`.
#[derive(Debug)]
pub struct RerankImportReport {
    pub preview: RerankPreview,
    /// Milliseconds the slowest question costs on this machine: as many
    /// passages as a search scores, each as long as the longest chunk.
    pub slowest_ms: u64,
    /// The recorded row when `--apply` was given; `None` for a preview.
    pub recorded: Option<RerankRow>,
}

/// Runs `f` on the store of a stopped Hub.
fn on_store<T>(
    root: &DataRoot,
    f: impl FnOnce(&Store) -> Result<T, ModelError>,
) -> Result<T, AdminError> {
    let lock = DataRootLock::acquire(root)?;
    let store = Store::open(root, &lock)?;
    let done = f(&store)?;
    store.shutdown(WRITER_STOP_TIMEOUT)?;
    drop(lock);
    Ok(done)
}

/// Checks a reranker brought as local files: every hash, the runtime, the
/// session, its scores against the published ones, and how long the
/// slowest question takes here. Written only with `apply`, as for
/// [`model_import`].
pub fn reranker_import(
    root: &DataRoot,
    source: &RerankSource,
    apply: bool,
) -> Result<RerankImportReport, AdminError> {
    let check = || -> Result<(RerankPreview, u64), ModelError> {
        let (preview, loaded) = rerank_registry::preview(source)?;
        Ok((preview, loaded.time_long_passages(RERANK_CANDIDATES)?))
    };
    if !apply {
        let (preview, slowest_ms) = check()?;
        return Ok(RerankImportReport {
            preview,
            slowest_ms,
            recorded: None,
        });
    }
    on_store(root, |store| {
        let (preview, slowest_ms) = check()?;
        rerank_registry::install(&root.models_dir(), source)?;
        let recorded = preview.clone();
        let row = registry::change(store, move |tx| {
            rerank_registry::record_import(tx, &recorded, None)
        })?;
        Ok(RerankImportReport {
            preview,
            slowest_ms,
            recorded: Some(row),
        })
    })
}

/// Publishes an imported reranker after loading it from the data root.
pub fn reranker_publish(root: &DataRoot, id: &str) -> Result<RerankRow, AdminError> {
    on_store(root, |store| {
        let row = registry::read(store, |conn| rerank_registry::get(conn, id))?
            .ok_or_else(|| ModelError::NotFound(id.to_owned()))?;
        drop(rerank_registry::load_installed(&root.models_dir(), &row)?);
        registry::change(store, move |tx| rerank_registry::publish(tx, &row.id, None))
    })
}

pub fn reranker_retire(root: &DataRoot, id: &str) -> Result<RerankRow, AdminError> {
    let id = id.to_owned();
    on_store(root, |store| {
        registry::change(store, move |tx| rerank_registry::retire(tx, &id))
    })
}

pub fn reranker_list(root: &DataRoot) -> Result<Vec<RerankRow>, AdminError> {
    on_store(root, |store| registry::read(store, rerank_registry::list))
}
