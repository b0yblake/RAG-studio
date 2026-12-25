//! Rerankers known to the Hub: the same steps as the embedding models of
//! [`crate::registry`] (preview, install, record as `verified`, publish,
//! retire, load), in their own table. A reranker keeps no data about
//! documents, so changing it never touches a vector.

use std::path::{Path, PathBuf};

use rag_store::rusqlite::{self, Connection, OptionalExtension, Row, Transaction, params};

use crate::ModelError;
use crate::manifest::RuntimeManifest;
use crate::registry::{
    Part, RUNTIME_MANIFEST_FILE, activate, deactivate, install_parts, installed_dirs, pretty,
};
use crate::rerank::{LoadedReranker, RerankManifest, RerankProbe};

pub const RERANKER_MANIFEST_FILE: &str = "rag-reranker.json";
const TABLE: &str = "rerankers";

/// Files the operator brings, with their manifests.
#[derive(Debug, Clone)]
pub struct RerankSource {
    pub model_dir: PathBuf,
    pub model: RerankManifest,
    pub runtime_dir: PathBuf,
    pub runtime: RuntimeManifest,
}

/// What an import would record; nothing is written yet.
#[derive(Debug, Clone, PartialEq)]
pub struct RerankPreview {
    pub id: String,
    pub fingerprint: String,
    pub model: RerankManifest,
    pub runtime: RuntimeManifest,
    pub probe: RerankProbe,
}

/// Checks the files, loads runtime and model and compares its scores with
/// the published ones. Returns the loaded model too.
pub fn preview(source: &RerankSource) -> Result<(RerankPreview, LoadedReranker), ModelError> {
    let loaded = LoadedReranker::load(
        &source.model_dir,
        &source.model,
        &source.runtime_dir,
        &source.runtime,
    )?;
    let preview = RerankPreview {
        id: source.model.id(),
        fingerprint: source.model.fingerprint(),
        model: source.model.clone(),
        runtime: source.runtime.clone(),
        probe: loaded.probe(),
    };
    Ok((preview, loaded))
}

/// Copies the source files under `models_dir/<id>/` and checks the copies.
pub fn install(models_dir: &Path, source: &RerankSource) -> Result<PathBuf, ModelError> {
    install_parts(
        models_dir,
        &source.model.id(),
        &Part {
            from: &source.model_dir,
            files: &source.model.files,
            manifest_name: RERANKER_MANIFEST_FILE,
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

#[derive(Debug, Clone, PartialEq)]
pub struct RerankRow {
    pub id: String,
    pub name: String,
    pub state: String,
    pub model: RerankManifest,
    pub runtime: RuntimeManifest,
    pub imported_at: String,
    pub published_at: Option<String>,
    pub retired_at: Option<String>,
}

const COLUMNS: &str =
    "id, name, fingerprint, state, manifest, runtime, imported_at, published_at, retired_at";

/// A row as stored: fingerprint, then the row with its manifests unparsed.
type Stored = (String, [String; 2], RerankRowParts);
type RerankRowParts = (
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
);

fn stored(r: &Row<'_>) -> rusqlite::Result<Stored> {
    Ok((
        r.get(2)?,
        [r.get(4)?, r.get(5)?],
        (
            r.get(0)?,
            r.get(1)?,
            r.get(3)?,
            r.get(6)?,
            r.get(7)?,
            r.get(8)?,
        ),
    ))
}

/// Parses the stored manifests; a row whose manifests no longer parse or
/// no longer match its fingerprint is reported, not used.
fn complete((fingerprint, manifests, parts): Stored) -> Result<RerankRow, ModelError> {
    let (id, name, state, imported_at, published_at, retired_at) = parts;
    let model = RerankManifest::parse(&manifests[0])?;
    let runtime = RuntimeManifest::parse(&manifests[1])?;
    if model.fingerprint() != fingerprint || model.id() != id {
        return Err(ModelError::ManifestInvalid(format!(
            "stored manifest of {id} does not match its fingerprint"
        )));
    }
    Ok(RerankRow {
        id,
        name,
        state,
        model,
        runtime,
        imported_at,
        published_at,
        retired_at,
    })
}

pub fn get(conn: &Connection, id: &str) -> Result<Option<RerankRow>, ModelError> {
    conn.query_row(
        &format!("SELECT {COLUMNS} FROM {TABLE} WHERE id = ?1"),
        [id],
        stored,
    )
    .optional()?
    .map(complete)
    .transpose()
}

fn found(conn: &Connection, id: &str) -> Result<RerankRow, ModelError> {
    get(conn, id)?.ok_or_else(|| ModelError::NotFound(id.to_owned()))
}

pub fn list(conn: &Connection) -> Result<Vec<RerankRow>, ModelError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM {TABLE} ORDER BY imported_at, id"
    ))?;
    let rows = stmt.query_map([], stored)?.collect::<Result<Vec<_>, _>>()?;
    rows.into_iter().map(complete).collect()
}

/// The active reranker, if one is published.
pub fn active(conn: &Connection) -> Result<Option<RerankRow>, ModelError> {
    conn.query_row(
        &format!("SELECT {COLUMNS} FROM {TABLE} WHERE state = 'active'"),
        [],
        stored,
    )
    .optional()?
    .map(complete)
    .transpose()
}

/// Records an installed, previewed reranker as `verified` (not used yet).
/// Importing the same one again returns the existing row unchanged.
pub fn record_import(
    tx: &Transaction<'_>,
    preview: &RerankPreview,
    by: Option<&str>,
) -> Result<RerankRow, ModelError> {
    tx.execute(
        &format!(
            "INSERT OR IGNORE INTO {TABLE}
                 (id, name, fingerprint, manifest, runtime, state, imported_by, imported_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'verified', ?6, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))"
        ),
        params![
            preview.id,
            preview.model.name,
            preview.fingerprint,
            pretty(&preview.model)?,
            pretty(&preview.runtime)?,
            by
        ],
    )?;
    found(tx, &preview.id)
}

/// Makes `id` the active reranker; the previous one is retired.
pub fn publish(tx: &Transaction<'_>, id: &str, by: Option<&str>) -> Result<RerankRow, ModelError> {
    let current = found(tx, id)?;
    activate(tx, TABLE, id, &current.state, by)?;
    found(tx, id)
}

/// Takes a reranker out of use: hybrid searches keep the RRF order.
pub fn retire(tx: &Transaction<'_>, id: &str) -> Result<RerankRow, ModelError> {
    deactivate(tx, TABLE, id)?;
    found(tx, id)
}

/// Loads an installed reranker, checking its files against the row.
pub fn load_installed(models_dir: &Path, row: &RerankRow) -> Result<LoadedReranker, ModelError> {
    let (model_dir, runtime_dir) = installed_dirs(models_dir, &row.id);
    LoadedReranker::load(&model_dir, &row.model, &runtime_dir, &row.runtime)
}
