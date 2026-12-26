//! One pairing at a time, in the background: the window asks for its state
//! while the person confirms the device in the browser. The code lives in
//! the pairing thread only and is wiped when it ends.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rag_bridge::hub::{self, PAIR_WAIT, PairProgress, PairRequest};
use rag_bridge::store::{Home, Purpose};
use serde::Serialize;
use zeroize::Zeroizing;

use crate::problem::Problem;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PairState {
    Idle,
    /// The code is on its way to the Hub.
    Claiming,
    /// The Hub knows this device; the person has to confirm it on the Web.
    Waiting {
        device_label: String,
        channel: String,
    },
    Done {
        binding_id: String,
    },
    Failed {
        problem: Problem,
    },
}

/// What the wizard collected, checked by the caller.
pub struct PairInput {
    pub hub: String,
    pub ca_file: Option<String>,
    pub project_id: String,
    pub device_name: String,
    pub channel: String,
    pub purpose: Purpose,
    pub code: Zeroizing<String>,
}

struct Run {
    /// Only the newest run may report.
    id: u64,
    state: PairState,
    cancel: Arc<AtomicBool>,
}

pub struct Pairing {
    run: Arc<Mutex<Run>>,
}

impl Default for Pairing {
    fn default() -> Self {
        Self {
            run: Arc::new(Mutex::new(Run {
                id: 0,
                state: PairState::Idle,
                cancel: Arc::default(),
            })),
        }
    }
}

fn lock(run: &Mutex<Run>) -> MutexGuard<'_, Run> {
    run.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Report {
    run: Arc<Mutex<Run>>,
    id: u64,
    cancel: Arc<AtomicBool>,
}

impl Report {
    fn set(&self, state: PairState) {
        let mut run = lock(&self.run);
        if run.id == self.id {
            run.state = state;
        }
    }
}

impl PairProgress for Report {
    fn claimed(&mut self, device_label: &str, channel: &str) {
        self.set(PairState::Waiting {
            device_label: device_label.to_owned(),
            channel: channel.to_owned(),
        });
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
}

impl Pairing {
    pub fn state(&self) -> PairState {
        lock(&self.run).state.clone()
    }

    pub fn start(&self, home: PathBuf, input: PairInput) -> Result<(), Problem> {
        let mut report = {
            let mut run = lock(&self.run);
            if matches!(run.state, PairState::Claiming | PairState::Waiting { .. }) {
                return Err(Problem::new(
                    "pairing_in_progress",
                    "a pairing is already waiting; cancel it first",
                ));
            }
            run.id += 1;
            run.state = PairState::Claiming;
            run.cancel = Arc::default();
            Report {
                run: Arc::clone(&self.run),
                id: run.id,
                cancel: Arc::clone(&run.cancel),
            }
        };
        std::thread::spawn(move || {
            let request = PairRequest {
                purpose: input.purpose,
                hub: &input.hub,
                project_id: &input.project_id,
                device_name: &input.device_name,
                ca_file: input.ca_file.as_deref(),
                resolve: None,
                code: &input.code,
                channel: Some(&input.channel),
            };
            let outcome = hub::pair(&Home::at(home), &request, &mut report, PAIR_WAIT);
            report.set(match outcome {
                Ok(record) => PairState::Done {
                    binding_id: record.binding_id,
                },
                Err(failure) => PairState::Failed {
                    problem: failure.into(),
                },
            });
        });
        Ok(())
    }

    /// Stops waiting, or puts a finished pairing away. The thread ends at
    /// its next step without asking for a credential.
    pub fn cancel(&self) {
        let mut run = lock(&self.run);
        run.cancel.store(true, Ordering::SeqCst);
        run.id += 1;
        run.state = PairState::Idle;
    }
}
