//! The publish worker inside the Hub process (L03-T04).
//!
//! One task advances pending jobs one transaction at a time
//! ([`rag_documents::worker::step`]). It wakes when a job is accepted, and
//! also polls, so jobs left by a crash or a restart are resumed without a
//! new request. It stops before the store closes.
//!
//! Debug builds read `RAG_HUB_FAILPOINT` (`after_claim`, `after_index`,
//! `during_activation`): the process then exits with
//! [`FAILPOINT_EXIT_CODE`] at that point, as a kill would. Release builds
//! ignore it.

use std::time::Duration;

use rag_documents::worker::{self, Fail, FailPoint, Step};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::server::AppState;

/// Exit code of a debug Hub stopped at a fail point.
pub const FAILPOINT_EXIT_CODE: i32 = 86;
const IDLE_POLL: Duration = Duration::from_secs(2);
const RETRY_AFTER_ERROR: Duration = Duration::from_secs(1);

/// The fail point requested for this process, if any (debug builds only).
pub fn fail_point_from_env() -> Option<Fail> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let value = std::env::var("RAG_HUB_FAILPOINT").ok()?;
    let at = FailPoint::parse(value.trim())?;
    tracing::warn!(?at, "worker fail point armed (debug build, test only)");
    Some(Fail {
        at,
        exit_code: Some(FAILPOINT_EXIT_CODE),
    })
}

/// Starts the worker. It runs until `stop` turns true.
pub fn spawn(
    state: AppState,
    mut stop: watch::Receiver<bool>,
    fail: Option<Fail>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            if *stop.borrow() {
                break;
            }
            let Some(store) = state.store() else {
                tokio::select! {
                    _ = stop.changed() => {}
                    _ = tokio::time::sleep(Duration::from_millis(200)) => {}
                }
                continue;
            };
            let wait = match tokio::task::spawn_blocking(move || worker::step(&store, fail)).await {
                Ok(Ok(Step::Advanced { .. })) => {
                    // A snapshot may have become active: new chunks to embed.
                    state.models().wake();
                    continue;
                }
                Ok(Ok(Step::Idle)) => IDLE_POLL,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "publish worker step failed; will retry");
                    RETRY_AFTER_ERROR
                }
                Err(error) => {
                    tracing::error!(%error, "publish worker task failed; will retry");
                    RETRY_AFTER_ERROR
                }
            };
            tokio::select! {
                _ = stop.changed() => {}
                _ = state.worker_wake().notified() => {}
                _ = tokio::time::sleep(wait) => {}
            }
        }
        tracing::info!("publish worker stopped");
    })
}
