//! The embedding worker inside the Hub process (L07-T02).
//!
//! It embeds, batch by batch, the chunks of active snapshots that have no
//! vector under the model in use ([`rag_models::jobs::step`]). It wakes
//! when the publish worker activates a snapshot and when a model becomes
//! ready, and also polls, so work left by a restart resumes on its own.
//! Every trigger looks at the same missing work, so duplicate triggers
//! collapse into one pass. Inference runs with no transaction open; the
//! Hub keeps answering (keyword search) while it runs.

use std::time::Duration;

use rag_models::jobs::{self, Step};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::server::AppState;

/// Chunks embedded per batch.
pub const BATCH: usize = 32;
const IDLE_POLL: Duration = Duration::from_secs(5);
const RETRY_AFTER_ERROR: Duration = Duration::from_secs(2);

/// Starts the worker. It runs until `stop` turns true; a batch in progress
/// finishes (or is dropped by its own checks) before the store closes.
pub fn spawn(state: AppState, mut stop: watch::Receiver<bool>) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            if *stop.borrow() {
                break;
            }
            let wait = match (state.store(), state.models().embedder()) {
                (Some(store), Some(embedder)) => {
                    let outcome = tokio::task::spawn_blocking(move || {
                        jobs::step(&store, embedder.as_ref(), BATCH)
                    })
                    .await;
                    match outcome {
                        Ok(Ok(Step::Done(report))) => {
                            state.models().stats().add(&report);
                            tracing::debug!(?report, "embedding batch stored");
                            continue;
                        }
                        Ok(Ok(Step::Dropped)) => {
                            state
                                .models()
                                .stats()
                                .dropped
                                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            tracing::info!("embedding batch dropped: the model changed");
                            continue;
                        }
                        Ok(Ok(Step::Idle)) => IDLE_POLL,
                        Ok(Err(error)) => {
                            tracing::warn!(code = error.code(), %error, "embedding batch failed; will retry");
                            RETRY_AFTER_ERROR
                        }
                        Err(error) => {
                            tracing::error!(%error, "embedding task failed; will retry");
                            RETRY_AFTER_ERROR
                        }
                    }
                }
                _ => IDLE_POLL,
            };
            tokio::select! {
                _ = stop.changed() => {}
                _ = state.models().woken().notified() => {}
                _ = tokio::time::sleep(wait) => {}
            }
        }
        tracing::info!("embedding worker stopped");
    })
}
