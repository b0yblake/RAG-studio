//! Embedding models of the Hub (L07-T01).
//!
//! A model reaches the Hub only as local files the operator brings: the
//! ONNX model and its tokenizer files with a manifest (`rag-model.json`), and
//! the ONNX Runtime DLL with its own manifest (`rag-runtime.json`). Nothing
//! here can download anything: `fastembed` is built without `hf-hub` and
//! `ort` loads the runtime from a file whose SHA-256 was checked first.
//!
//! Import is two steps: [`registry::preview`] checks every file hash, loads
//! the runtime, builds the session and runs a probe (dimensions, finite
//! unit vectors, query/passage order) without writing anything;
//! [`registry::install`] copies the files under the data root and checks the
//! copies again, then [`registry::record_import`] stores the model as
//! `verified`. Only [`registry::publish`] makes it the active model. At every
//! start the Hub loads the active model from the data root, checking the
//! hashes recorded in the database again ([`registry::load_installed`]).
//!
//! A reranker ([`rerank`]) goes through the same steps with its own table
//! ([`rerank_registry`]); its probe compares scores with the published ones.
//!
//! [`jobs`] embeds the chunks of active snapshots that have no vector yet
//! under the active model (L07-T02), reusing vectors by input key.
//!
//! [`Embedder`] is what the rest of the Hub sees: document vectors carry
//! the passage prefix, query vectors the query prefix, and every vector is
//! checked (dimensions, finite, non-zero) and returned with unit length.

pub mod engine;
pub mod error;
pub mod jobs;
pub mod manifest;
pub mod registry;
pub mod rerank;
pub mod rerank_registry;
pub mod runtime;
pub mod vector;

pub use engine::{Embedded, Embedder, LoadedModel};
pub use error::ModelError;
pub use manifest::{ModelManifest, RuntimeManifest};
pub use rerank::{LoadedReranker, RerankManifest, Scorer};
