//! Scoring passages inside a search, within a time budget (L07-T04,
//! ADR 0010). One thread owns the model and takes one question at a time
//! from a short queue. A search waits until its deadline and no longer:
//! late, turned away or failed, it goes on with the fused order and says so
//! in its warnings.
//!
//! An inference cannot be interrupted, so a question is scored passage by
//! passage: work nobody waits for any more stops after the passage in
//! progress, and a question short of time is answered with the scores of
//! its first passages when they are enough. Neither question nor passages
//! are logged or kept.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rag_models::{ModelError, Scorer};
use rag_search::service::RERANK_ENOUGH;

/// Time a search may spend on reranking, waiting included: PLAN 7 gives a
/// hybrid search 2.5 s at p95, network and database included.
pub const BUDGET: Duration = Duration::from_millis(2200);
/// Questions that may wait behind the one being scored. More would only
/// wait to time out.
pub const WAITING: usize = 4;

/// Why a question has no scores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoScores {
    /// The queue is full.
    Busy,
    /// Not done at the deadline.
    Late,
    Failed,
}

impl NoScores {
    /// The warning the search gives.
    pub fn warning(self) -> &'static str {
        match self {
            Self::Busy => "rerank_busy",
            Self::Late => "rerank_timeout",
            Self::Failed => "rerank_failed",
        }
    }
}

struct Job {
    question: String,
    passages: Vec<String>,
    deadline: Instant,
    reply: SyncSender<Result<Vec<f32>, ModelError>>,
}

/// A reranker in use: its scorer and the thread that runs it.
pub struct Reranker {
    scorer: Arc<dyn Scorer>,
    queue: Mutex<Option<SyncSender<Job>>>,
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Reranker {
    pub fn start(scorer: Arc<dyn Scorer>) -> std::io::Result<Self> {
        let (queue, jobs) = sync_channel(WAITING);
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::Builder::new()
            .name("rerank".to_owned())
            .spawn({
                let (scorer, stop) = (Arc::clone(&scorer), Arc::clone(&stop));
                move || run(scorer.as_ref(), &jobs, &stop)
            })?;
        Ok(Self {
            scorer,
            queue: Mutex::new(Some(queue)),
            stop,
            thread: Mutex::new(Some(thread)),
        })
    }

    pub fn scorer(&self) -> &dyn Scorer {
        self.scorer.as_ref()
    }

    /// One score per passage, in order; without the last ones when there is
    /// no time for them and [`RERANK_ENOUGH`] are there. Blocks until
    /// `deadline` at most.
    pub fn scores(
        &self,
        question: &str,
        passages: Vec<String>,
        deadline: Instant,
    ) -> Result<Vec<f32>, NoScores> {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(NoScores::Late);
        }
        let queue = self
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or(NoScores::Failed)?;
        let (reply, answer) = sync_channel(1);
        queue
            .try_send(Job {
                question: question.to_owned(),
                passages,
                deadline,
                reply,
            })
            .map_err(|error| match error {
                TrySendError::Full(_) => NoScores::Busy,
                TrySendError::Disconnected(_) => NoScores::Failed,
            })?;
        drop(queue);
        match answer.recv_timeout(left) {
            Ok(Ok(scores)) => Ok(scores),
            Ok(Err(error)) => {
                tracing::warn!(code = error.code(), "reranking failed; fused order kept");
                Err(NoScores::Failed)
            }
            // No reply: the deadline passed here or in the thread, unless
            // the thread is gone.
            Err(_) if Instant::now() < deadline => Err(NoScores::Failed),
            Err(_) => Err(NoScores::Late),
        }
    }

    /// Lets the thread finish the passage in progress and end.
    fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
    }

    /// Stops the thread and waits for it (blocking).
    pub fn close(&self) {
        self.stop();
        let thread = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if thread.is_some_and(|thread| thread.join().is_err()) {
            tracing::error!("the reranking thread had panicked");
        }
    }
}

impl Drop for Reranker {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run(scorer: &dyn Scorer, jobs: &Receiver<Job>, stop: &AtomicBool) {
    for job in jobs {
        if let Some(outcome) = score(scorer, &job, stop) {
            let _ = job.reply.try_send(outcome);
        }
    }
}

/// `None` when the question is no longer worth scoring.
fn score(
    scorer: &dyn Scorer,
    job: &Job,
    stop: &AtomicBool,
) -> Option<Result<Vec<f32>, ModelError>> {
    let started = Instant::now();
    let elapsed = || u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let mut scores = Vec::with_capacity(job.passages.len());
    let mut slowest = Duration::ZERO;
    for passage in &job.passages {
        let now = Instant::now();
        // The next passage may take as long as the slowest so far.
        if scores.len() >= RERANK_ENOUGH && now + slowest >= job.deadline {
            break;
        }
        if stop.load(Ordering::Relaxed) || now >= job.deadline {
            tracing::debug!(
                scored = scores.len(),
                passages = job.passages.len(),
                ms = elapsed(),
                "question given up"
            );
            return None;
        }
        match scorer.score(&job.question, passage) {
            Ok(score) => scores.push(score),
            Err(error) => return Some(Err(error)),
        }
        slowest = slowest.max(now.elapsed());
    }
    tracing::debug!(
        scored = scores.len(),
        passages = job.passages.len(),
        ms = elapsed(),
        "question scored"
    );
    Some(Ok(scores))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc;

    use super::*;

    /// Scores a passage with its length. Each passage waits for a word on
    /// `go` when there is one; "bad" fails.
    struct Fake {
        scored: AtomicUsize,
        entered: mpsc::SyncSender<()>,
        go: Option<Mutex<Receiver<()>>>,
    }

    impl Scorer for Fake {
        fn model_id(&self) -> &str {
            "rfake"
        }
        fn min_best(&self) -> f32 {
            0.0
        }
        fn min_each(&self) -> f32 {
            0.0
        }
        fn score(&self, _: &str, passage: &str) -> Result<f32, ModelError> {
            self.scored.fetch_add(1, Ordering::SeqCst);
            let _ = self.entered.try_send(());
            if let Some(go) = &self.go {
                let _ = go.lock().expect("go").recv();
            }
            if passage == "bad" {
                return Err(ModelError::Inference("fake".to_owned()));
            }
            Ok(passage.len() as f32)
        }
    }

    type Held = (Arc<Fake>, Reranker, Receiver<()>, mpsc::Sender<()>);

    /// A reranker whose every passage waits for `go`.
    fn held() -> Held {
        let (entered, started) = sync_channel(64);
        let (go, wait) = mpsc::channel();
        let fake = Arc::new(Fake {
            scored: AtomicUsize::new(0),
            entered,
            go: Some(Mutex::new(wait)),
        });
        let reranker = Reranker::start(Arc::clone(&fake) as Arc<dyn Scorer>).expect("thread");
        (fake, reranker, started, go)
    }

    fn texts(all: &[&str]) -> Vec<String> {
        all.iter().map(|t| (*t).to_owned()).collect()
    }

    fn soon(ms: u64) -> Instant {
        Instant::now() + Duration::from_millis(ms)
    }

    #[test]
    fn scores_come_in_the_order_of_the_passages_and_a_failure_is_not_a_score() {
        let (entered, _started) = sync_channel(64);
        let reranker = Reranker::start(Arc::new(Fake {
            scored: AtomicUsize::new(0),
            entered,
            go: None,
        }))
        .expect("thread");
        let long = soon(10_000);
        assert_eq!(
            reranker.scores("q", texts(&["ccc", "a", "bb"]), long),
            Ok(vec![3.0, 1.0, 2.0])
        );
        assert_eq!(
            reranker.scores("q", texts(&["a", "bad", "bb"]), long),
            Err(NoScores::Failed)
        );
        // It keeps working after a failure, and refuses once closed.
        assert_eq!(reranker.scores("q", texts(&["a"]), long), Ok(vec![1.0]));
        assert_eq!(
            reranker.scores("q", texts(&["a"]), Instant::now()),
            Err(NoScores::Late)
        );
        reranker.close();
        assert_eq!(
            reranker.scores("q", texts(&["a"]), long),
            Err(NoScores::Failed)
        );
    }

    #[test]
    fn a_late_question_returns_at_its_deadline_and_its_work_stops() {
        let (fake, reranker, started, go) = held();
        let asked = Instant::now();
        let late = reranker.scores("q", texts(&["a", "b", "c"]), soon(150));
        assert_eq!(late, Err(NoScores::Late));
        assert!(asked.elapsed() < Duration::from_secs(5));
        started.recv().expect("the first passage was started");
        // The passage in progress ends; the two others are never scored,
        // and the next question is.
        go.send(()).expect("go");
        go.send(()).expect("go");
        assert_eq!(
            reranker.scores("q", texts(&["dddd"]), soon(10_000)),
            Ok(vec![4.0])
        );
        assert_eq!(fake.scored.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_question_short_of_time_gets_the_scores_of_its_first_passages() {
        let (fake, reranker, started, go) = held();
        std::thread::scope(|scope| {
            let asked = scope.spawn(|| {
                let passages = texts(&["a"; RERANK_ENOUGH + 2]);
                reranker.scores("q", passages, soon(3_000))
            });
            started.recv().expect("started");
            // The first passage takes over half of the time: another one
            // as slow would not end before the deadline.
            std::thread::sleep(Duration::from_millis(1_600));
            for _ in 0..RERANK_ENOUGH + 2 {
                go.send(()).expect("go");
            }
            assert_eq!(asked.join().expect("thread"), Ok(vec![1.0; RERANK_ENOUGH]));
        });
        assert_eq!(fake.scored.load(Ordering::SeqCst), RERANK_ENOUGH);
    }

    #[test]
    fn a_full_queue_turns_a_question_away_at_once() {
        let (_fake, reranker, started, go) = held();
        std::thread::scope(|scope| {
            let ask = || scope.spawn(|| reranker.scores("q", texts(&["a"]), soon(20_000)));
            let mut asked = vec![ask()];
            started.recv().expect("one question is being scored");
            // One more than fits: it returns while the model is still held.
            asked.extend((0..=WAITING).map(|_| ask()));
            while !asked.iter().any(|a| a.is_finished()) {
                std::thread::sleep(Duration::from_millis(5));
            }
            for _ in 0..=WAITING {
                go.send(()).expect("go");
            }
            let answers: Vec<_> = asked
                .into_iter()
                .map(|a| a.join().expect("thread"))
                .collect();
            let count = |wanted: &Result<Vec<f32>, NoScores>| {
                answers.iter().filter(|a| *a == wanted).count()
            };
            assert_eq!(count(&Err(NoScores::Busy)), 1, "{answers:?}");
            assert_eq!(count(&Ok(vec![1.0])), 1 + WAITING, "{answers:?}");
        });
    }

    #[test]
    fn closing_ends_the_question_in_progress() {
        let (fake, reranker, started, go) = held();
        std::thread::scope(|scope| {
            let asked = scope.spawn(|| reranker.scores("q", texts(&["a", "b", "c"]), soon(20_000)));
            started.recv().expect("started");
            reranker.stop();
            go.send(()).expect("go");
            assert_eq!(asked.join().expect("thread"), Err(NoScores::Failed));
        });
        reranker.close();
        assert_eq!(fake.scored.load(Ordering::SeqCst), 1);
    }
}
