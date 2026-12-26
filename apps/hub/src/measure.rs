//! Where the time of each read goes (L13-T01), so that a slow search can be
//! told from a waiting one, and a good answer from one the Hub had to give
//! without its models.
//!
//! Every read has a trace id, the request id its reply carries
//! (`x-request-id`), and the reply says how long the Hub worked on it
//! (`Server-Timing`). What the client waited beyond that is the network and
//! the client's own work: only the client can measure it.
//!
//! Kept in memory per project, channel, tool and mode, since the Hub
//! started: counts, and the steps of the last [`RECENT`] answers. No query,
//! no text, no person, no document and no trace id is kept.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{HeaderName, HeaderValue};
use axum::response::Response;
use serde::Serialize;

use crate::server::{AppState, Arrived, Ctx};

/// Answers whose steps are kept, per project, channel, tool and mode.
pub const RECENT: usize = 200;
/// An answer slower than this is logged with its steps: the p95 a hybrid
/// search may take (PLAN 7.2).
const SLOW: Duration = Duration::from_millis(2500);

/// A step of a read. Steps do not overlap: together they are the total.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// From the request's headers to knowing who asks.
    Auth,
    /// Waiting for the Hub's turn to work on it.
    Queue,
    /// Embedding the question.
    Embedding,
    /// Deciding what the caller may read, before and after the search.
    Access,
    Keyword,
    Vector,
    /// Waiting behind other questions for the reranker.
    RerankQueue,
    Rerank,
}

const STEPS: usize = 8;
/// Steps by name, in the order of [`Step`]; then what no step covers
/// (reading the body, choosing and quoting passages, building the reply)
/// and the total.
pub const STEP_NAMES: [&str; STEPS + 2] = [
    "auth",
    "queue",
    "embedding",
    "access",
    "keyword",
    "vector",
    "rerank_queue",
    "rerank",
    "other",
    "total",
];

/// The time of one read, by step.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Spent([Duration; STEPS]);

impl Spent {
    pub fn add(&mut self, step: Step, time: Duration) {
        self.0[step as usize] += time;
    }

    pub fn merge(&mut self, other: &Self) {
        for (mine, theirs) in self.0.iter_mut().zip(other.0) {
            *mine += theirs;
        }
    }

    /// Microseconds of every step, of the rest, and of the whole.
    fn micros(&self, total: Duration) -> [u32; STEPS + 2] {
        let us = |d: Duration| u32::try_from(d.as_micros()).unwrap_or(u32::MAX);
        let steps: Duration = self.0.iter().sum();
        let mut out = [0; STEPS + 2];
        for (slot, step) in out.iter_mut().zip(self.0) {
            *slot = us(step);
        }
        out[STEPS] = us(total.saturating_sub(steps));
        out[STEPS + 1] = us(total);
        out
    }
}

/// How an answered read ran.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Answered {
    /// Of a search: `keyword`, `hybrid`, or `fallback` when `auto` had to do
    /// without vectors (never reported as hybrid). Of a chunk: `open`, or
    /// `more` for its next window. Empty for a status.
    pub mode: &'static str,
    /// The reply's `status` (searches only).
    pub status: Option<&'static str>,
    /// What the models did: `reranked`, a warning of the reply, and
    /// `model_loading` or `model_failed` in place of `model_unavailable`.
    pub notes: Vec<&'static str>,
    /// Passages in the reply.
    pub passages: usize,
}

/// One read while it is served. Extracted right after the reader: what came
/// before is authentication.
#[derive(Debug)]
pub(crate) struct Trace {
    arrived: Instant,
    pub(crate) spent: Spent,
    pub(crate) answered: Answered,
    pub(crate) query_embeddings: u64,
}

impl FromRequestParts<AppState> for Trace {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &AppState) -> Result<Self, Self::Rejection> {
        let now = Instant::now();
        let arrived = parts.extensions.get::<Arrived>().map_or(now, |at| at.0);
        let mut spent = Spent::default();
        spent.add(Step::Auth, now.saturating_duration_since(arrived));
        Ok(Self {
            arrived,
            spent,
            answered: Answered::default(),
            query_embeddings: 0,
        })
    }
}

impl Trace {
    pub(crate) fn total(&self) -> Duration {
        self.arrived.elapsed()
    }
}

/// Tells the client how long the Hub worked on the reply, so that it can
/// measure the network on its own clock.
pub(crate) fn server_timing(response: &mut Response, total: Duration) {
    let value = format!("hub;dur={:.1}", total.as_secs_f64() * 1000.0);
    if let Ok(value) = HeaderValue::from_str(&value) {
        response
            .headers_mut()
            .insert(HeaderName::from_static("server-timing"), value);
    }
}

/// Which reads a row covers.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    project_id: String,
    channel: &'static str,
    tool: &'static str,
    /// The mode of an answer, or the code of a failure.
    what: &'static str,
}

#[derive(Debug, Default)]
struct Answers {
    calls: u64,
    response_bytes: u64,
    passages: u64,
    query_embeddings: u64,
    statuses: BTreeMap<&'static str, u64>,
    notes: BTreeMap<&'static str, u64>,
    recent: VecDeque<[u32; STEPS + 2]>,
}

#[derive(Debug, Default)]
struct Rows {
    answers: BTreeMap<Key, Answers>,
    failures: BTreeMap<Key, u64>,
}

#[derive(Debug, Default)]
pub struct Measures {
    rows: Mutex<Rows>,
}

/// Percentiles of one step in milliseconds, over the last answers.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct StepTime {
    pub step: &'static str,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
}

/// Answers of one tool in one mode on one channel.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AnswerRow {
    pub channel: &'static str,
    pub tool: &'static str,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub mode: &'static str,
    pub calls: u64,
    pub passages: u64,
    pub response_bytes: u64,
    pub query_embeddings: u64,
    pub statuses: BTreeMap<&'static str, u64>,
    pub notes: BTreeMap<&'static str, u64>,
    /// Answers the times below are of.
    pub timed: usize,
    pub steps: Vec<StepTime>,
}

/// Reads that were not answered. Their time is left out of the steps above:
/// a refusal is quick and would make the answers look faster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FailureRow {
    pub channel: &'static str,
    pub tool: &'static str,
    pub code: &'static str,
    pub calls: u64,
}

/// The value at `share` of the sorted samples, by nearest rank.
fn percentile(sorted: &[u32], share: f64) -> u32 {
    let rank = (share * sorted.len() as f64).ceil() as usize;
    sorted
        .get(rank.max(1) - 1)
        .or(sorted.last())
        .copied()
        .unwrap_or(0)
}

/// Milliseconds with one decimal, as shown and as compared.
fn ms(micros: u32) -> f64 {
    (f64::from(micros) / 100.0).round() / 10.0
}

fn step_times(recent: &VecDeque<[u32; STEPS + 2]>) -> Vec<StepTime> {
    STEP_NAMES
        .iter()
        .enumerate()
        .map(|(i, step)| {
            let mut all: Vec<u32> = recent.iter().map(|sample| sample[i]).collect();
            all.sort_unstable();
            StepTime {
                step,
                p50_ms: ms(percentile(&all, 0.50)),
                p95_ms: ms(percentile(&all, 0.95)),
                max_ms: ms(all.last().copied().unwrap_or(0)),
            }
        })
        .collect()
}

impl Measures {
    fn rows(&self) -> std::sync::MutexGuard<'_, Rows> {
        self.rows.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts an answered read of someone who may read the project.
    pub(crate) fn answered(
        &self,
        ctx: &Ctx,
        (project_id, channel, tool): (&str, &'static str, &'static str),
        trace: Trace,
        total: Duration,
        bytes: u64,
    ) {
        let sample = trace.spent.micros(total);
        let line = || {
            STEP_NAMES
                .iter()
                .zip(sample)
                .map(|(name, us)| format!("{name}={:.1}", ms(us)))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let (request_id, mode) = (&ctx.request_id, trace.answered.mode);
        if total > SLOW {
            tracing::info!(%request_id, tool, channel, mode, bytes, steps_ms = %line(), "slow read");
        } else {
            tracing::debug!(%request_id, tool, channel, mode, bytes, steps_ms = %line(), "read");
        }
        let mut rows = self.rows();
        let row = rows
            .answers
            .entry(Key {
                project_id: project_id.to_owned(),
                channel,
                tool,
                what: mode,
            })
            .or_default();
        row.calls += 1;
        row.response_bytes += bytes;
        row.passages += u64::try_from(trace.answered.passages).unwrap_or(u64::MAX);
        row.query_embeddings += trace.query_embeddings;
        if let Some(status) = trace.answered.status {
            *row.statuses.entry(status).or_default() += 1;
        }
        for note in trace.answered.notes {
            *row.notes.entry(note).or_default() += 1;
        }
        if row.recent.len() == RECENT {
            row.recent.pop_front();
        }
        row.recent.push_back(sample);
    }

    /// Counts a read that was not answered.
    pub(crate) fn failed(
        &self,
        ctx: &Ctx,
        (project_id, channel, tool): (&str, &'static str, &'static str),
        code: &'static str,
        total: Duration,
    ) {
        tracing::debug!(
            request_id = %ctx.request_id,
            tool,
            channel,
            code,
            total_ms = total.as_millis(),
            "read not answered"
        );
        *self
            .rows()
            .failures
            .entry(Key {
                project_id: project_id.to_owned(),
                channel,
                tool,
                what: code,
            })
            .or_default() += 1;
    }

    /// The project's answers and failures.
    pub fn of_project(&self, project_id: &str) -> (Vec<AnswerRow>, Vec<FailureRow>) {
        let rows = self.rows();
        let answers = rows
            .answers
            .iter()
            .filter(|(key, _)| key.project_id == project_id)
            .map(|(key, row)| AnswerRow {
                channel: key.channel,
                tool: key.tool,
                mode: key.what,
                calls: row.calls,
                passages: row.passages,
                response_bytes: row.response_bytes,
                query_embeddings: row.query_embeddings,
                statuses: row.statuses.clone(),
                notes: row.notes.clone(),
                timed: row.recent.len(),
                steps: step_times(&row.recent),
            })
            .collect();
        let failures = rows
            .failures
            .iter()
            .filter(|(key, _)| key.project_id == project_id)
            .map(|(key, calls)| FailureRow {
                channel: key.channel,
                tool: key.tool,
                code: key.what,
                calls: *calls,
            })
            .collect();
        (answers, failures)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> Ctx {
        Ctx {
            request_id: "r".into(),
            peer: None,
        }
    }

    fn trace(mode: &'static str, keyword_ms: u64) -> Trace {
        let mut spent = Spent::default();
        spent.add(Step::Keyword, Duration::from_millis(keyword_ms));
        Trace {
            arrived: Instant::now(),
            spent,
            answered: Answered {
                mode,
                status: Some("ok"),
                notes: vec!["reranked"],
                passages: 3,
            },
            query_embeddings: 1,
        }
    }

    #[test]
    fn steps_and_the_rest_are_the_total() {
        let mut spent = Spent::default();
        spent.add(Step::Auth, Duration::from_micros(300));
        spent.add(Step::Keyword, Duration::from_micros(500));
        spent.add(Step::Keyword, Duration::from_micros(200));
        let sample = spent.micros(Duration::from_micros(1500));
        assert_eq!(sample[Step::Auth as usize], 300);
        assert_eq!(sample[Step::Keyword as usize], 700);
        assert_eq!(sample[..=STEPS].iter().sum::<u32>(), 1500);
        assert_eq!(sample[STEPS + 1], 1500);
        // Clocks read apart may make the steps longer than the whole.
        assert_eq!(spent.micros(Duration::from_micros(900))[STEPS], 0);
    }

    #[test]
    fn percentiles_are_of_the_last_answers_only() {
        let measures = Measures::default();
        let key = ("p", "web", "search");
        // One slow answer, then enough others to push it out.
        measures.answered(&ctx(), key, trace("hybrid", 9), Duration::from_secs(9), 10);
        for n in 1..=RECENT as u64 {
            let total = Duration::from_millis(n);
            measures.answered(&ctx(), key, trace("hybrid", 0), total, 10);
        }
        let (rows, failures) = measures.of_project("p");
        assert!(failures.is_empty());
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!((row.calls, row.timed), (RECENT as u64 + 1, RECENT));
        assert_eq!((row.passages, row.response_bytes), (603, 2010));
        assert_eq!(row.notes["reranked"], 201);
        let total = row.steps.last().expect("total");
        assert_eq!(
            (total.step, total.p50_ms, total.p95_ms, total.max_ms),
            ("total", 100.0, 190.0, 200.0)
        );
    }

    #[test]
    fn projects_channels_modes_and_failures_stay_apart() {
        let measures = Measures::default();
        let fast = Duration::from_millis(5);
        for (project, channel, mode) in [
            ("p", "web", "hybrid"),
            ("p", "web", "fallback"),
            ("p", "claude_cloud", "hybrid"),
            ("q", "web", "hybrid"),
        ] {
            measures.answered(
                &ctx(),
                (project, channel, "search"),
                trace(mode, 1),
                fast,
                7,
            );
        }
        measures.failed(&ctx(), ("p", "web", "search"), "search_timeout", fast);
        let (rows, failures) = measures.of_project("p");
        let shown: Vec<_> = rows.iter().map(|r| (r.channel, r.mode, r.calls)).collect();
        assert_eq!(
            shown,
            [
                ("claude_cloud", "hybrid", 1),
                ("web", "fallback", 1),
                ("web", "hybrid", 1)
            ]
        );
        assert_eq!(failures.len(), 1);
        assert_eq!((failures[0].code, failures[0].calls), ("search_timeout", 1));
        assert_eq!(measures.of_project("other"), (Vec::new(), Vec::new()));
    }
}
