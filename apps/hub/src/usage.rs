//! What reading the index costs (L08-T01, K06): requests, bytes of the
//! replies and query embeddings per project, channel and tool, counted
//! since the Hub started; and the byte budget of one identity.
//!
//! This is the second of two separate costs. The first, making document
//! vectors, is counted per index run ([`rag_index::runs`]). The Hub does
//! not know where one question ends in an AI host, so it counts requests
//! and never claims a figure per question. No query, text or person is
//! kept here: only totals.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use axum::body::HttpBody;
use axum::http::StatusCode;
use axum::response::Response;
use rag_auth::AuthError;
use rag_auth::policy::{self, Action, Decision};
use serde::Serialize;

use crate::device_routes::Reader;
use crate::measure::{Trace, server_timing};
use crate::routes::{Fail, read, respond};
use crate::server::{AppState, Ctx};

/// The channel name of a person's own session.
pub(crate) const WEB: &str = "web";

/// Whose byte budget a read spends.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Reading {
    pub user_id: String,
    pub channel: &'static str,
    pub project_id: String,
}

/// Totals of one tool on one channel of one project.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Reads {
    /// Requests answered. For `get_chunk`: chunk windows opened.
    pub calls: u64,
    /// Requests of someone who may read the project that were not
    /// answered (invalid, stale, over budget, unavailable).
    pub errors: u64,
    /// Bytes of every reply body counted here, errors included.
    pub response_bytes: u64,
    /// Queries embedded: never stored, never counted as document vectors.
    pub query_embeddings: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolReads {
    pub channel: &'static str,
    pub tool: &'static str,
    #[serde(flatten)]
    pub reads: Reads,
}

#[derive(Debug)]
pub struct Usage {
    since: Instant,
    /// (project, channel, tool). Only projects that exist get an entry.
    reads: Mutex<BTreeMap<(String, &'static str, &'static str), Reads>>,
}

impl Default for Usage {
    fn default() -> Self {
        Self {
            since: Instant::now(),
            reads: Mutex::default(),
        }
    }
}

impl Usage {
    /// How long these totals have been counting.
    pub fn seconds(&self) -> u64 {
        self.since.elapsed().as_secs()
    }

    fn add(&self, reading: &Reading, tool: &'static str, more: Reads) {
        let mut reads = self.reads.lock().unwrap_or_else(PoisonError::into_inner);
        let total = reads
            .entry((reading.project_id.clone(), reading.channel, tool))
            .or_default();
        total.calls += more.calls;
        total.errors += more.errors;
        total.response_bytes += more.response_bytes;
        total.query_embeddings += more.query_embeddings;
    }

    /// The project's totals, by channel and tool.
    pub fn of_project(&self, project_id: &str) -> Vec<ToolReads> {
        self.reads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|((project, _, _), _)| project == project_id)
            .map(|((_, channel, tool), reads)| ToolReads {
                channel,
                tool,
                reads: *reads,
            })
            .collect()
    }
}

/// Refuses a read whose identity already spent its bytes for this minute,
/// before anything is searched or embedded.
pub(crate) fn admit(state: &AppState, reader: &Reader, project_id: &str) -> Result<(), Fail> {
    state
        .byte_limiter()
        .has_budget(reader.reading(project_id))
        .map_err(|retry_after_secs| Fail::Auth(AuthError::RateLimited { retry_after_secs }))
}

/// Builds the reply of a read and counts it: its bytes against the
/// identity's budget, whatever the outcome, and into the project's totals
/// and measurements unless the reader has no access (those are audited, not
/// counted).
pub(crate) async fn finish(
    state: &AppState,
    ctx: &Ctx,
    reader: &Reader,
    project_id: &str,
    tool: &'static str,
    trace: Trace,
    result: Result<Response, Fail>,
) -> Response {
    let failure = result.as_ref().err().map(Fail::code);
    let mut response = respond(ctx, result);
    let total = trace.total();
    server_timing(&mut response, total);
    let bytes = response.body().size_hint().exact().unwrap_or_default();
    let reading = reader.reading(project_id);
    state.byte_limiter().spend(reading.clone(), bytes);
    let ok = response.status() == StatusCode::OK;
    let query_embeddings = trace.query_embeddings;
    if ok || may_read(state, reader, project_id).await {
        state.usage().add(
            &reading,
            tool,
            Reads {
                calls: u64::from(ok),
                errors: u64::from(!ok),
                response_bytes: bytes,
                query_embeddings,
            },
        );
        let read = (project_id, reading.channel, tool);
        match failure {
            None => state.measures().answered(ctx, read, trace, total, bytes),
            Some(code) => state.measures().failed(ctx, read, code, total),
        }
    }
    response
}

async fn may_read(state: &AppState, reader: &Reader, project_id: &str) -> bool {
    if matches!(reader, Reader::Device(session) if session.project_id != project_id) {
        return false;
    }
    let (actor, project) = (reader.principal().clone(), project_id.to_owned());
    read(state, move |conn| {
        policy::authorize(conn, &actor, &project, Action::ViewProject)
    })
    .await
    .is_ok_and(|decision| matches!(decision, Decision::Allow { .. }))
}
