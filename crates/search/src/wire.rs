//! The JSON the Hub sends for search, `get_chunk` and status: one shape for
//! REST now and the MCP tools from L06. Field names are part of the
//! retrieval contract ([`crate::evidence::CONTRACT`]); the K01 grader reads
//! exactly this.

use serde::Serialize;

use crate::evidence::{ChunkWindow, IndexStatus};
use crate::scope::GitMark;
use crate::service::{Hit, SearchResponse};

/// Lines in the document, from 1, both included.
#[derive(Debug, Clone, Serialize)]
pub struct Locator {
    pub line_start: usize,
    pub line_end: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct HitBody {
    pub doc_id: String,
    pub revision: String,
    pub chunk_id: String,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git: Option<GitMark>,
    pub heading: String,
    pub section_path: String,
    pub heading_match: bool,
    pub locator: Locator,
    pub excerpt: String,
    /// Only sent when true: the chunk has more text than the excerpt.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
    pub source_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relation: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub related_doc_id: Option<String>,
}

impl From<Hit> for HitBody {
    fn from(hit: Hit) -> Self {
        Self {
            doc_id: hit.doc_id,
            revision: hit.revision,
            chunk_id: hit.chunk_id,
            path: hit.path,
            git: hit.git,
            heading: hit.heading,
            section_path: hit.section_path,
            heading_match: hit.heading_match,
            locator: Locator {
                line_start: hit.line_start,
                line_end: hit.line_end,
            },
            excerpt: hit.excerpt,
            partial: hit.partial,
            source_url: hit.source_url,
            relation: hit.relation,
            related_doc_id: hit.related_doc_id,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchReply {
    pub project_id: String,
    pub snapshot: Option<String>,
    pub mode_used: &'static str,
    pub status: &'static str,
    pub truncated: bool,
    pub warnings: Vec<&'static str>,
    pub hits: Vec<HitBody>,
}

impl From<SearchResponse> for SearchReply {
    fn from(found: SearchResponse) -> Self {
        Self {
            project_id: found.project_id,
            snapshot: found.snapshot,
            mode_used: found.mode_used,
            status: found.status,
            truncated: found.truncated,
            warnings: found.warnings,
            hits: found.hits.into_iter().map(HitBody::from).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ChunkReply {
    pub project_id: String,
    pub snapshot: String,
    pub doc_id: String,
    pub revision: String,
    pub chunk_id: String,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git: Option<GitMark>,
    pub heading: String,
    pub section_path: String,
    pub locator: Locator,
    pub offset: usize,
    pub chunk_bytes: usize,
    pub text: String,
    pub next_cursor: Option<String>,
    pub source_url: String,
}

impl From<ChunkWindow> for ChunkReply {
    fn from(window: ChunkWindow) -> Self {
        Self {
            project_id: window.project_id,
            snapshot: window.snapshot,
            doc_id: window.doc_id,
            revision: window.revision,
            chunk_id: window.chunk_id,
            path: window.path,
            git: window.git,
            heading: window.heading,
            section_path: window.section_path,
            locator: Locator {
                line_start: window.line_start,
                line_end: window.line_end,
            },
            offset: window.offset,
            chunk_bytes: window.chunk_bytes,
            text: window.text,
            next_cursor: window.next_cursor,
            source_url: window.source_url,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct StatusReply {
    pub project_id: String,
    pub snapshot: Option<String>,
    pub activated_at: Option<String>,
    pub fresh: bool,
    pub documents: usize,
    pub chunks: usize,
    pub modes: Vec<&'static str>,
    pub embedding: Option<String>,
    pub chunker: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code_chunker: Option<&'static str>,
    pub contract: &'static str,
    pub capabilities: Vec<&'static str>,
    pub warnings: Vec<&'static str>,
}

impl From<IndexStatus> for StatusReply {
    fn from(status: IndexStatus) -> Self {
        Self {
            project_id: status.project_id,
            snapshot: status.snapshot,
            activated_at: status.activated_at,
            fresh: status.fresh,
            documents: status.documents,
            chunks: status.chunks,
            modes: status.modes,
            embedding: status.embedding,
            chunker: status.chunker,
            code_chunker: status.code_chunker,
            contract: status.contract,
            capabilities: status.capabilities,
            warnings: status.warnings,
        }
    }
}
