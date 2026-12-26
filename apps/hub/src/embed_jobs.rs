//! The embedding worker inside the Hub process (L07-T02).
//!
//! It embeds, batch by batch, the chunks of active snapshots that have no
//! vector under the model in use ([`rag_models::jobs::step`]). It wakes
//! when the publish worker activates a snapshot and when a model becomes
//! ready, and also polls, so work left by a restart resumes on its own.
//! Every trigger looks at the same missing work, so duplicate triggers
//! collapse into one pass. Inference runs with no transaction open; the
//! Hub keeps answering (keyword search) while it runs.
//!
//! Questions go first (L13-T02): the model embeds a few passages at a time,
//! so a question waits for a few, not for a batch, and the worker stands
//! back between them while someone is searching. A small change is embedded
//! at once, and a busy Hub still gets its vectors, only slower.

use std::sync::Arc;
use std::time::Duration;

use rag_models::ModelError;
use rag_models::engine::{Embedded, Embedder};
use rag_models::jobs::{self, Step};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::server::AppState;
use crate::turns::Turns;

/// Chunks embedded per batch.
pub const BATCH: usize = 32;
/// Passages embedded before the worker looks whether someone is searching.
const AT_ONCE: usize = 4;
/// The longest the worker stands back before its next passages.
const STAND_BACK: Duration = Duration::from_millis(250);
const IDLE_POLL: Duration = Duration::from_secs(5);
const RETRY_AFTER_ERROR: Duration = Duration::from_secs(2);

/// The embedder of the worker, which lets questions go first.
struct Polite<'a> {
    embedder: &'a dyn Embedder,
    turns: &'a Turns,
}

impl Embedder for Polite<'_> {
    fn model_id(&self) -> &str {
        self.embedder.model_id()
    }
    fn fingerprint(&self) -> &str {
        self.embedder.fingerprint()
    }
    fn dimensions(&self) -> usize {
        self.embedder.dimensions()
    }
    fn passage_input(&self, text: &str) -> String {
        self.embedder.passage_input(text)
    }
    fn query_input(&self, text: &str) -> String {
        self.embedder.query_input(text)
    }
    fn embed_inputs(&self, inputs: &[String]) -> Result<Vec<Embedded>, ModelError> {
        let mut out = Vec::with_capacity(inputs.len());
        for (i, some) in inputs.chunks(AT_ONCE).enumerate() {
            if i > 0 {
                self.turns.stand_back(STAND_BACK);
            }
            out.extend(self.embedder.embed_inputs(some)?);
        }
        Ok(out)
    }
}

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
                    let turns = Arc::clone(state.turns());
                    let outcome = tokio::task::spawn_blocking(move || {
                        let polite = Polite {
                            embedder: embedder.as_ref(),
                            turns: &turns,
                        };
                        jobs::step(&store, &polite, BATCH)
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

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Instant;

    use super::*;

    /// Embeds a text as its length, and notes how many came at a time.
    #[derive(Default)]
    struct Lengths(Mutex<Vec<usize>>);

    impl Embedder for Lengths {
        fn model_id(&self) -> &str {
            "m"
        }
        fn fingerprint(&self) -> &str {
            "f"
        }
        fn dimensions(&self) -> usize {
            1
        }
        fn passage_input(&self, text: &str) -> String {
            text.to_owned()
        }
        fn query_input(&self, text: &str) -> String {
            text.to_owned()
        }
        fn embed_inputs(&self, inputs: &[String]) -> Result<Vec<Embedded>, ModelError> {
            self.0.lock().expect("calls").push(inputs.len());
            Ok(inputs
                .iter()
                .map(|input| Embedded {
                    vector: vec![input.len() as f32],
                    tokens: 1,
                    truncated: false,
                })
                .collect())
        }
    }

    #[test]
    fn the_worker_stands_back_while_someone_searches_but_never_stops() {
        let turns = Arc::new(Turns::new(1));
        let embedder = Lengths::default();
        let polite = Polite {
            embedder: &embedder,
            turns: &turns,
        };
        let inputs: Vec<String> = (1..=10).map(|n| "x".repeat(n)).collect();
        let timed = |inputs: &[String]| {
            let started = Instant::now();
            let vectors = polite.embed_inputs(inputs).expect("vectors");
            let lengths: Vec<usize> = vectors.iter().map(|v| v.vector[0] as usize).collect();
            assert_eq!(lengths, (1..=inputs.len()).collect::<Vec<_>>());
            started.elapsed()
        };
        assert!(timed(&inputs) < STAND_BACK, "nobody searches");
        assert_eq!(*embedder.0.lock().expect("calls"), [4, 4, 2]);

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("runtime");
        let turn = rt.block_on(turns.take("a", STAND_BACK)).expect("turn");
        // Only between its passages: a small change does not wait at all.
        assert!(timed(&inputs[..AT_ONCE]) < STAND_BACK);
        let busy = timed(&inputs);
        assert!(busy >= 2 * STAND_BACK, "{busy:?}");
        assert!(busy < 8 * STAND_BACK, "{busy:?}");
        drop(turn);
        assert!(timed(&inputs) < STAND_BACK);
    }
}
