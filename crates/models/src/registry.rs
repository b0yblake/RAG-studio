//! Models known to the Hub: import (preview, install, record), publish,
//! retire and load from the data root.
//!
//! Layout under the models directory of the data root:
//! `<id>/model/` (model files and `rag-model.json`) and `<id>/runtime/`
//! (`onnxruntime.dll` and `rag-runtime.json`). The database row keeps both
//! manifests; loading checks the files against the row, not against the
//! JSON files next to them, so a replaced file and a replaced manifest are
//! both caught.

use std::path::{Path, PathBuf};

use rag_store::Store;
use rag_store::rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::engine::{LoadedModel, ProbeReport};
use crate::manifest::{ModelManifest, RuntimeManifest, verify_files};
use crate::{Embedder, ModelError};

pub const MODEL_MANIFEST_FILE: &str = "rag-model.json";
pub const RUNTIME_MANIFEST_FILE: &str = "rag-runtime.json";

/// Files the operator brings, with their manifests.
#[derive(Debug, Clone)]
pub struct Source {
    pub model_dir: PathBuf,
    pub model: ModelManifest,
    pub runtime_dir: PathBuf,
    pub runtime: RuntimeManifest,
}

/// What an import would record; nothing is written yet.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    pub id: String,
    pub fingerprint: String,
    pub model: ModelManifest,
    pub runtime: RuntimeManifest,
    pub probe: ProbeReport,
}

/// Checks the files, loads runtime and model and runs the probe. Returns
/// the loaded model too, so a caller can keep using it.
pub fn preview(source: &Source) -> Result<(Preview, LoadedModel), ModelError> {
    let loaded = LoadedModel::load(
        &source.model_dir,
        &source.model,
        &source.runtime_dir,
        &source.runtime,
    )?;
    let preview = Preview {
        id: loaded.model_id().to_owned(),
        fingerprint: loaded.fingerprint().to_owned(),
        model: source.model.clone(),
        runtime: source.runtime.clone(),
        probe: loaded.probe().clone(),
    };
    Ok((preview, loaded))
}

/// Directories of an installed model.
pub fn installed_dirs(models_dir: &Path, id: &str) -> (PathBuf, PathBuf) {
    let base = models_dir.join(id);
    (base.join("model"), base.join("runtime"))
}

fn copy_verified(
    from: &Path,
    to: &Path,
    files: &std::collections::BTreeMap<String, String>,
    manifest_name: &str,
    manifest_json: &str,
) -> Result<(), ModelError> {
    std::fs::create_dir_all(to)?;
    for name in files.keys() {
        let target = to.join(name);
        if let Some(folder) = target.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::copy(from.join(name), target)?;
    }
    std::fs::write(to.join(manifest_name), manifest_json)?;
    verify_files(to, files)
}

/// One folder of files to install, with the manifest written next to them.
pub(crate) struct Part<'a> {
    pub from: &'a Path,
    pub files: &'a std::collections::BTreeMap<String, String>,
    pub manifest_name: &'static str,
    pub manifest_json: String,
}

/// Copies the source files under `models_dir/<id>/` and checks the copies.
/// An existing, intact install is kept as is.
pub fn install(models_dir: &Path, source: &Source) -> Result<PathBuf, ModelError> {
    install_parts(
        models_dir,
        &source.model.id(),
        &Part {
            from: &source.model_dir,
            files: &source.model.files,
            manifest_name: MODEL_MANIFEST_FILE,
            manifest_json: pretty(&source.model)?,
        },
        &Part {
            from: &source.runtime_dir,
            files: &source.runtime.files,
            manifest_name: RUNTIME_MANIFEST_FILE,
            manifest_json: pretty(&source.runtime)?,
        },
    )
}

pub(crate) fn install_parts(
    models_dir: &Path,
    id: &str,
    model: &Part<'_>,
    runtime: &Part<'_>,
) -> Result<PathBuf, ModelError> {
    let base = models_dir.join(id);
    let (model_dir, runtime_dir) = installed_dirs(models_dir, id);
    if verify_files(&model_dir, model.files).is_ok()
        && verify_files(&runtime_dir, runtime.files).is_ok()
    {
        return Ok(base);
    }
    let staging = models_dir.join(format!(".staging-{id}"));
    if staging.exists() {
        std::fs::remove_dir_all(&staging)?;
    }
    let copy = |part: &Part<'_>, to: &str| {
        copy_verified(
            part.from,
            &staging.join(to),
            part.files,
            part.manifest_name,
            &part.manifest_json,
        )
    };
    let result = copy(model, "model").and_then(|()| copy(runtime, "runtime"));
    if let Err(error) = result {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(error);
    }
    if base.exists() {
        std::fs::remove_dir_all(&base)?;
    }
    std::fs::rename(&staging, &base)?;
    Ok(base)
}

pub(crate) fn pretty<T: serde::Serialize>(value: &T) -> Result<String, ModelError> {
    serde_json::to_string_pretty(value).map_err(|e| ModelError::ManifestInvalid(e.to_string()))
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelRow {
    pub id: String,
    pub name: String,
    pub fingerprint: String,
    pub dimensions: usize,
    pub state: String,
    pub model: ModelManifest,
    pub runtime: RuntimeManifest,
    pub imported_at: String,
    pub published_at: Option<String>,
    pub retired_at: Option<String>,
}

const COLUMNS: &str = "id, name, fingerprint, dimensions, state, manifest, runtime, imported_at, published_at, retired_at";

/// A row as stored, before its manifests are parsed.
struct Raw {
    id: String,
    name: String,
    fingerprint: String,
    dimensions: i64,
    state: String,
    manifest: String,
    runtime: String,
    imported_at: String,
    published_at: Option<String>,
    retired_at: Option<String>,
}

fn raw(r: &rag_store::rusqlite::Row<'_>) -> rag_store::rusqlite::Result<Raw> {
    Ok(Raw {
        id: r.get(0)?,
        name: r.get(1)?,
        fingerprint: r.get(2)?,
        dimensions: r.get(3)?,
        state: r.get(4)?,
        manifest: r.get(5)?,
        runtime: r.get(6)?,
        imported_at: r.get(7)?,
        published_at: r.get(8)?,
        retired_at: r.get(9)?,
    })
}

/// Parses the stored manifests; a row whose manifests no longer parse or
/// no longer match its fingerprint is reported, not used.
fn complete(raw: Raw) -> Result<ModelRow, ModelError> {
    let model = ModelManifest::parse(&raw.manifest)?;
    let runtime = RuntimeManifest::parse(&raw.runtime)?;
    if model.fingerprint() != raw.fingerprint
        || model.id() != raw.id
        || i64::try_from(model.dimensions).ok() != Some(raw.dimensions)
    {
        return Err(ModelError::ManifestInvalid(format!(
            "stored manifest of {} does not match its fingerprint",
            raw.id
        )));
    }
    Ok(ModelRow {
        id: raw.id,
        name: raw.name,
        fingerprint: raw.fingerprint,
        dimensions: model.dimensions,
        state: raw.state,
        model,
        runtime,
        imported_at: raw.imported_at,
        published_at: raw.published_at,
        retired_at: raw.retired_at,
    })
}
/// Runs one registry change on the store's writer. A model error undoes
/// everything `f` wrote (savepoint) and is returned as is.
pub fn change<T, F>(store: &Store, f: F) -> Result<T, ModelError>
where
    T: Send + 'static,
    F: FnOnce(&Transaction<'_>) -> Result<T, ModelError> + Send + 'static,
{
    store
        .write(move |tx| {
            tx.execute_batch("SAVEPOINT model_change")?;
            let outcome = f(tx);
            if outcome.is_err() {
                tx.execute_batch("ROLLBACK TO model_change")?;
            }
            tx.execute_batch("RELEASE model_change")?;
            Ok(outcome)
        })
        .map_err(|e| ModelError::Store(e.to_string()))?
}

/// Reads the registry on a fresh read-only connection.
pub fn read<T>(
    store: &Store,
    f: impl FnOnce(&Connection) -> Result<T, ModelError>,
) -> Result<T, ModelError> {
    store
        .read(|conn| Ok(f(conn)))
        .map_err(|e| ModelError::Store(e.to_string()))?
}

pub fn get(conn: &Connection, id: &str) -> Result<Option<ModelRow>, ModelError> {
    let found = conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM embedding_models WHERE id = ?1"),
            [id],
            raw,
        )
        .optional()?;
    found.map(complete).transpose()
}

pub fn list(conn: &Connection) -> Result<Vec<ModelRow>, ModelError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM embedding_models ORDER BY imported_at, id"
    ))?;
    let rows = stmt.query_map([], raw)?.collect::<Result<Vec<_>, _>>()?;
    rows.into_iter().map(complete).collect()
}

/// The active model, if one is published.
pub fn active(conn: &Connection) -> Result<Option<ModelRow>, ModelError> {
    let id: Option<String> = conn
        .query_row(
            "SELECT id FROM embedding_models WHERE state = 'active'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    match id {
        Some(id) => get(conn, &id),
        None => Ok(None),
    }
}

/// Records an installed, previewed model as `verified` (not used yet).
/// Importing the same model again returns the existing row unchanged.
pub fn record_import(
    tx: &Transaction<'_>,
    preview: &Preview,
    by: Option<&str>,
) -> Result<ModelRow, ModelError> {
    let model_json = serde_json::to_string(&preview.model)
        .map_err(|e| ModelError::ManifestInvalid(e.to_string()))?;
    let runtime_json = serde_json::to_string(&preview.runtime)
        .map_err(|e| ModelError::ManifestInvalid(e.to_string()))?;
    tx.execute(
        "INSERT OR IGNORE INTO embedding_models
             (id, name, fingerprint, dimensions, manifest, runtime, state, imported_by, imported_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'verified', ?7, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))",
        params![
            preview.id,
            preview.model.name,
            preview.fingerprint,
            preview.model.dimensions as i64,
            model_json,
            runtime_json,
            by
        ],
    )?;
    get(tx, &preview.id)?.ok_or_else(|| ModelError::NotFound(preview.id.clone()))
}

/// Moves row `id` of `table` to `active` and retires the one that was.
pub(crate) fn activate(
    tx: &Transaction<'_>,
    table: &'static str,
    id: &str,
    state: &str,
    by: Option<&str>,
) -> Result<(), ModelError> {
    match state {
        "active" => return Ok(()),
        "verified" | "retired" => {}
        other => {
            return Err(ModelError::WrongState {
                id: id.to_owned(),
                state: other.to_owned(),
                action: "publish",
            });
        }
    }
    tx.execute(
        &format!(
            "UPDATE {table} SET state = 'retired',
                 retired_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE state = 'active'"
        ),
        [],
    )?;
    tx.execute(
        &format!(
            "UPDATE {table} SET state = 'active', published_by = ?2,
                 published_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), retired_at = NULL
             WHERE id = ?1"
        ),
        params![id, by],
    )?;
    Ok(())
}

/// Moves row `id` of `table` to `retired`, if it is not already.
pub(crate) fn deactivate(
    tx: &Transaction<'_>,
    table: &'static str,
    id: &str,
) -> Result<(), ModelError> {
    tx.execute(
        &format!(
            "UPDATE {table} SET state = 'retired',
                 retired_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
             WHERE id = ?1 AND state <> 'retired'"
        ),
        [id],
    )?;
    Ok(())
}

/// Makes `id` the active model; the previous active model is retired. Its
/// vectors stay stored (keyed by model) but are no longer read.
pub fn publish(tx: &Transaction<'_>, id: &str, by: Option<&str>) -> Result<ModelRow, ModelError> {
    let current = get(tx, id)?.ok_or_else(|| ModelError::NotFound(id.to_owned()))?;
    activate(tx, "embedding_models", id, &current.state, by)?;
    if current.state != "active" {
        rag_index::runs::start_for_model(tx, id)?;
    }
    get(tx, id)?.ok_or_else(|| ModelError::NotFound(id.to_owned()))
}

/// Takes a model out of use. Searches fall back to keywords until another
/// model is published.
pub fn retire(tx: &Transaction<'_>, id: &str) -> Result<ModelRow, ModelError> {
    deactivate(tx, "embedding_models", id)?;
    get(tx, id)?.ok_or_else(|| ModelError::NotFound(id.to_owned()))
}

/// Loads an installed model, checking its files against the database row.
pub fn load_installed(models_dir: &Path, model: &ModelRow) -> Result<LoadedModel, ModelError> {
    let (model_dir, runtime_dir) = installed_dirs(models_dir, &model.id);
    LoadedModel::load(&model_dir, &model.model, &runtime_dir, &model.runtime)
}
