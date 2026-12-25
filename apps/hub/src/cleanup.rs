//! The index clean-up inside the Hub process (L08-T01): removes chunks,
//! search keys and vectors that nothing can read any more
//! ([`rag_index::cleanup`]), when the Hub starts and then every
//! [`EVERY`]. It only frees space: a withdrawn text or a lost permission is
//! refused by the request itself, before and without this.

use std::time::Duration;

use rag_index::cleanup::{self, Cleaned, KEEP_REPLACED_HOURS};
use rag_store::{Store, StoreError};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::server::AppState;

const EVERY: Duration = Duration::from_secs(10 * 60);
const WAIT_FOR_STORE: Duration = Duration::from_millis(500);
/// Between two steps, so that queued writes get their turn.
const PAUSE: Duration = Duration::from_millis(20);

/// Starts the clean-up. It runs until `stop` turns true; a step in progress
/// (one short transaction) finishes before the store closes.
pub fn spawn(state: AppState, mut stop: watch::Receiver<bool>) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut cleaned = Cleaned::default();
        loop {
            if *stop.borrow() {
                break;
            }
            let wait = match state.store() {
                None => WAIT_FOR_STORE,
                Some(store) => match tokio::task::spawn_blocking(move || step(&store)).await {
                    Ok(Ok(done)) if !done.is_empty() => {
                        cleaned.add(done);
                        PAUSE
                    }
                    Ok(Ok(_)) => {
                        if !cleaned.is_empty() {
                            tracing::info!(?cleaned, "index clean-up done");
                            cleaned = Cleaned::default();
                        }
                        EVERY
                    }
                    Ok(Err(error)) => {
                        tracing::warn!(%error, "index clean-up failed; will retry");
                        EVERY
                    }
                    Err(error) => {
                        tracing::error!(%error, "index clean-up task failed; will retry");
                        EVERY
                    }
                },
            };
            tokio::select! {
                _ = stop.changed() => {}
                _ = tokio::time::sleep(wait) => {}
            }
        }
    })
}

fn step(store: &Store) -> Result<Cleaned, StoreError> {
    store.write(|tx| Ok(cleanup::step(tx, KEEP_REPLACED_HOURS)?))
}
