//! RAG Studio Hub: the one process that owns the knowledge store.
//!
//! The same [`Hub`] runtime serves the console mode (`rag-hub run`) and the
//! Windows Service mode (`rag-hub service`). Web, and later REST and MCP,
//! go through the same router and state.

pub mod admin;
pub mod cleanup;
pub mod config;
mod device_routes;
mod docs_routes;
pub mod embed_jobs;
mod index_routes;
pub mod jobs;
mod knowledge_routes;
pub mod limiter;
pub mod logging;
pub mod mcp_routes;
pub mod measure;
mod measure_routes;
pub mod models;
pub mod rerank;
pub mod rerankers;
pub mod routes;
pub mod runtime;
mod search_routes;
pub mod server;
#[cfg(windows)]
pub mod service;
pub mod site;
mod stop;
pub mod tls;
pub mod turns;
mod upload_routes;
pub mod usage;

pub use runtime::{Hub, HubConfig, HubError, RunningHub};

use rag_core::version::BuildInfo;

pub fn build_info() -> BuildInfo {
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    BuildInfo::new(env!("CARGO_PKG_VERSION"), profile)
}
