//! HTTP contract shared by the Hub router, the Web client and the tests.

use serde::{Deserialize, Serialize};

pub const HEALTH_PATH: &str = "/healthz";
pub const READY_PATH: &str = "/readyz";
pub const VERSION_PATH: &str = "/api/v1/version";
pub const API_PREFIX: &str = "/api";

// Accounts, sessions, projects (L02, ADR 0002).
pub const LOGIN_PATH: &str = "/api/v1/auth/login";
pub const LOGOUT_PATH: &str = "/api/v1/auth/logout";
pub const ME_PATH: &str = "/api/v1/me";
pub const ME_PASSWORD_PATH: &str = "/api/v1/me/password";
pub const USERS_PATH: &str = "/api/v1/users";
pub const USER_PATH: &str = "/api/v1/users/{user_id}";
pub const PROJECTS_PATH: &str = "/api/v1/projects";
pub const PROJECT_PATH: &str = "/api/v1/projects/{project_id}";
pub const MEMBERS_PATH: &str = "/api/v1/projects/{project_id}/members";
pub const MEMBER_PATH: &str = "/api/v1/projects/{project_id}/members/{user_id}";

// Documents, drafts and published sources (L03, PLAN 4.2).
pub const DOCUMENTS_PATH: &str = "/api/v1/projects/{project_id}/documents";
pub const DOCUMENT_PATH: &str = "/api/v1/projects/{project_id}/documents/{document_id}";
pub const DOCUMENT_SOURCE_PATH: &str =
    "/api/v1/projects/{project_id}/documents/{document_id}/source";
pub const DOCUMENT_DRAFTS_PATH: &str =
    "/api/v1/projects/{project_id}/documents/{document_id}/drafts";
pub const DRAFT_PATH: &str = "/api/v1/projects/{project_id}/drafts/{draft_id}";
pub const DOCUMENT_PUBLISH_PATH: &str =
    "/api/v1/projects/{project_id}/documents/{document_id}/publish";
pub const JOB_PATH: &str = "/api/v1/projects/{project_id}/jobs/{job_id}";
pub const JOB_CANCEL_PATH: &str = "/api/v1/projects/{project_id}/jobs/{job_id}/cancel";
pub const DOCUMENT_WITHDRAW_PATH: &str =
    "/api/v1/projects/{project_id}/documents/{document_id}/withdraw";
/// The exact bytes of one published revision, as cited by a search hit.
pub const DOCUMENT_REVISION_SOURCE_PATH: &str =
    "/api/v1/projects/{project_id}/documents/{document_id}/revisions/{revision_id}/source";
/// The published revisions of a document, for people who may write it (L12).
pub const DOCUMENT_REVISIONS_PATH: &str =
    "/api/v1/projects/{project_id}/documents/{document_id}/revisions";
/// Who answers for a document, when it is in effect and what it replaces:
/// read, and proposed by a writer (L12, K03).
pub const DOCUMENT_PROFILE_PATH: &str =
    "/api/v1/projects/{project_id}/documents/{document_id}/profile";
/// Approval, refusal or withdrawal of a proposed profile.
pub const DOCUMENT_PROFILE_DECISION_PATH: &str =
    "/api/v1/projects/{project_id}/documents/{document_id}/profile/decision";
/// Keyword search over what the caller may read now (L03-T03, PLAN 4.2).
pub const SEARCH_PATH: &str = "/api/v1/projects/{project_id}/search";
/// Index status over what the caller may read now (L03-T05, PLAN 4.2).
pub const STATUS_PATH: &str = "/api/v1/projects/{project_id}/status";
/// One window of a chunk returned by a search of that snapshot (K04).
pub const CHUNK_PATH: &str =
    "/api/v1/projects/{project_id}/snapshots/{snapshot_id}/chunks/{chunk_id}";

/// Index runs of a project, and a request to sync (project admins only,
/// L08-T01, PLAN 4.2). A run of a job has the job's id.
pub const INDEX_RUNS_PATH: &str = "/api/v1/projects/{project_id}/index-runs";
pub const INDEX_RUN_PATH: &str = "/api/v1/projects/{project_id}/index-runs/{job_id}";
/// Where the time of the project's reads went (project admins only, L13).
pub const MEASUREMENTS_PATH: &str = "/api/v1/projects/{project_id}/measurements";

// Device pairing and read-only AI credentials (L05, ADR 0007).
/// A signed-in person asks for a one-time pairing code.
pub const PAIRINGS_PATH: &str = "/api/v1/pairings";
pub const PAIRING_PATH: &str = "/api/v1/pairings/{pairing_id}";
pub const PAIRING_CONFIRM_PATH: &str = "/api/v1/pairings/{pairing_id}/confirm";
pub const PAIRING_CANCEL_PATH: &str = "/api/v1/pairings/{pairing_id}/cancel";
/// The device sends the code it was given (no session).
pub const PAIRING_CLAIM_PATH: &str = "/api/v1/pairings/claim";
/// The device takes its credential once the person confirmed (no session).
pub const PAIRING_REDEEM_PATH: &str = "/api/v1/pairings/{pairing_id}/redeem";
/// The device exchanges its refresh token (no session).
pub const DEVICE_TOKEN_PATH: &str = "/api/v1/device/token";
/// The device revokes its own binding with its access token, when the
/// person disconnects it on that machine (L06-T03; no session).
pub const DEVICE_REVOKE_PATH: &str = "/api/v1/device/revoke";
pub const BINDINGS_PATH: &str = "/api/v1/bindings";
pub const BINDING_REVOKE_PATH: &str = "/api/v1/bindings/{binding_id}/revoke";
/// Cloud channels opened for a project (project admins change them).
pub const PROJECT_CHANNELS_PATH: &str = "/api/v1/projects/{project_id}/channels";
/// Cloud channels one document is shared with (project admins).
pub const DOCUMENT_CHANNELS_PATH: &str =
    "/api/v1/projects/{project_id}/documents/{document_id}/channels";

/// Drafts of approved files from a folder on a person's machine (L11,
/// ADR 0013). Only a credential paired for uploading is accepted.
pub const SYNC_COMPARE_PATH: &str = "/api/v1/projects/{project_id}/sync/compare";
pub const SYNC_DRAFTS_PATH: &str = "/api/v1/projects/{project_id}/sync/drafts";

/// Embedding models of the Hub (operators only, L07).
pub const ADMIN_MODELS_PATH: &str = "/api/v1/admin/models";
pub const ADMIN_MODEL_PUBLISH_PATH: &str = "/api/v1/admin/models/{model_id}/publish";
pub const ADMIN_MODEL_RETIRE_PATH: &str = "/api/v1/admin/models/{model_id}/retire";
/// Rerankers are listed with the models.
pub const ADMIN_RERANKER_PUBLISH_PATH: &str = "/api/v1/admin/rerankers/{reranker_id}/publish";
pub const ADMIN_RERANKER_RETIRE_PATH: &str = "/api/v1/admin/rerankers/{reranker_id}/retire";

/// MCP over HTTPS for AI clients that sign in with OAuth (L09). Outside
/// `/api`: no Web session, no device credential, one access token per
/// request.
pub const MCP_PATH: &str = "/mcp/projects/{project_id}";
/// Where such a client signs in (RFC 9728). Public.
pub const MCP_METADATA_PATH: &str =
    "/.well-known/oauth-protected-resource/mcp/projects/{project_id}";
/// The clients a person may allow for a project, and allowing one.
pub const MCP_CLIENTS_PATH: &str = "/api/v1/projects/{project_id}/mcp-clients";
/// Who an account is at the identity provider (operators only).
pub const USER_IDENTITY_PATH: &str = "/api/v1/users/{user_id}/identity";

/// Header carrying the client's retry key on publish requests.
pub const IDEMPOTENCY_KEY_HEADER: &str = "idempotency-key";

/// Header carrying the CSRF token on state-changing requests.
pub const CSRF_HEADER: &str = "x-csrf-token";

/// Every route the Hub registers. A router test checks that each one
/// answers and that nothing else under `/api` does.
pub const REGISTERED_ROUTES: &[&str] = &[
    HEALTH_PATH,
    READY_PATH,
    VERSION_PATH,
    LOGIN_PATH,
    LOGOUT_PATH,
    ME_PATH,
    ME_PASSWORD_PATH,
    USERS_PATH,
    USER_PATH,
    PROJECTS_PATH,
    PROJECT_PATH,
    MEMBERS_PATH,
    MEMBER_PATH,
    DOCUMENTS_PATH,
    DOCUMENT_PATH,
    DOCUMENT_SOURCE_PATH,
    DOCUMENT_DRAFTS_PATH,
    DRAFT_PATH,
    DOCUMENT_PUBLISH_PATH,
    JOB_PATH,
    JOB_CANCEL_PATH,
    DOCUMENT_WITHDRAW_PATH,
    DOCUMENT_REVISION_SOURCE_PATH,
    DOCUMENT_REVISIONS_PATH,
    DOCUMENT_PROFILE_PATH,
    DOCUMENT_PROFILE_DECISION_PATH,
    SEARCH_PATH,
    STATUS_PATH,
    CHUNK_PATH,
    INDEX_RUNS_PATH,
    INDEX_RUN_PATH,
    MEASUREMENTS_PATH,
    PAIRINGS_PATH,
    PAIRING_PATH,
    PAIRING_CONFIRM_PATH,
    PAIRING_CANCEL_PATH,
    PAIRING_CLAIM_PATH,
    PAIRING_REDEEM_PATH,
    DEVICE_TOKEN_PATH,
    DEVICE_REVOKE_PATH,
    BINDINGS_PATH,
    BINDING_REVOKE_PATH,
    PROJECT_CHANNELS_PATH,
    DOCUMENT_CHANNELS_PATH,
    SYNC_COMPARE_PATH,
    SYNC_DRAFTS_PATH,
    ADMIN_MODELS_PATH,
    ADMIN_MODEL_PUBLISH_PATH,
    ADMIN_MODEL_RETIRE_PATH,
    ADMIN_RERANKER_PUBLISH_PATH,
    ADMIN_RERANKER_RETIRE_PATH,
    MCP_PATH,
    MCP_METADATA_PATH,
    MCP_CLIENTS_PATH,
    USER_IDENTITY_PATH,
];

/// Studio has no chat and generates no answers (PLAN 4.6). No route may
/// contain one of these path segments.
pub const FORBIDDEN_SEGMENTS: &[&str] = &["ask", "chat"];

pub fn has_forbidden_segment(path: &str) -> bool {
    path.split('/').any(|segment| {
        FORBIDDEN_SEGMENTS
            .iter()
            .any(|forbidden| segment.eq_ignore_ascii_case(forbidden))
    })
}

pub mod error_code {
    pub const NOT_FOUND: &str = "not_found";
    pub const WEB_UI_UNAVAILABLE: &str = "web_ui_unavailable";
    pub const INTERNAL: &str = "internal";
    /// The request named a host this Hub does not serve (421).
    pub const INVALID_HOST: &str = "invalid_host";
    /// State-changing request without an allowed `Origin` (403).
    pub const ORIGIN_REJECTED: &str = "origin_rejected";
    /// State-changing request without the session's CSRF token (403).
    pub const CSRF_REJECTED: &str = "csrf_rejected";
    pub const UNAUTHENTICATED: &str = "unauthenticated";
    pub const INVALID_CREDENTIALS: &str = "invalid_credentials";
    pub const RATE_LIMITED: &str = "rate_limited";
    /// Too many searches are waiting; ask again in a moment (503).
    pub const SEARCH_BUSY: &str = "search_busy";
    /// The search took too long and was stopped (504).
    pub const SEARCH_TIMEOUT: &str = "search_timeout";
    pub const INVALID_REQUEST: &str = "invalid_request";
    pub const PAYLOAD_TOO_LARGE: &str = "payload_too_large";
    /// The store could not answer; the request is denied (fail closed).
    pub const UNAVAILABLE: &str = "unavailable";
    /// The Hub's disk is full: nothing of this request was saved (503).
    pub const STORAGE_FULL: &str = "storage_full";
    /// A document is over the pilot limit of 512 KiB (413).
    pub const DOCUMENT_TOO_LARGE: &str = "document_too_large";
    /// A write without `If-Match`, or with `*` (428).
    pub const PRECONDITION_REQUIRED: &str = "precondition_required";
    /// `If-Match` names an ETag that is no longer current (412).
    pub const ETAG_MISMATCH: &str = "etag_mismatch";
    /// The draft's base is no longer the head: redo it on the head (409).
    pub const BASE_CHANGED: &str = "base_changed";
    /// The endpoint needs a person's session; device credentials only
    /// read status, search and chunks (401).
    pub const SESSION_REQUIRED: &str = "session_required";
    /// A request carried both a session cookie and a device credential
    /// (400).
    pub const AMBIGUOUS_CREDENTIALS: &str = "ambiguous_credentials";
    /// The endpoint is for a device's own credential (401).
    pub const DEVICE_CREDENTIAL_REQUIRED: &str = "device_credential_required";
    /// A device credential made for reading was used to upload, or the
    /// other way round (403).
    pub const WRONG_CREDENTIAL_PURPOSE: &str = "wrong_credential_purpose";
    /// MCP over HTTPS needs an access token of the identity provider (401).
    pub const ACCESS_TOKEN_REQUIRED: &str = "access_token_required";
    /// The access token lacks the scope the endpoint needs (403).
    pub const INSUFFICIENT_SCOPE: &str = "insufficient_scope";
    /// The identity provider's keys are not available (503).
    pub const IDENTITY_PROVIDER_UNAVAILABLE: &str = "identity_provider_unavailable";
    /// This Hub is not configured for MCP over HTTPS (501).
    pub const MCP_OFF: &str = "mcp_off";
}

pub mod readiness_reason {
    pub const DB_STARTING: &str = "db_starting";
    pub const DB_UNAVAILABLE: &str = "db_unavailable";
    pub const SHUTTING_DOWN: &str = "shutting_down";
}

pub const STATUS_OK: &str = "ok";
pub const STATUS_READY: &str = "ready";
pub const STATUS_NOT_READY: &str = "not_ready";

/// Liveness. Exactly `{"status":"ok"}`; it must never carry configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Health {
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Readiness {
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiError {
    pub error: ErrorBody,
    pub request_id: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registered_routes_have_no_chat_or_ask() {
        for route in REGISTERED_ROUTES {
            assert!(!has_forbidden_segment(route), "{route} is forbidden");
        }
    }

    #[test]
    fn forbidden_segments_are_detected_anywhere_and_any_case() {
        for path in [
            "/ask",
            "/chat",
            "/api/v1/ask",
            "/api/v1/projects/p/CHAT",
            "/Ask/",
        ] {
            assert!(has_forbidden_segment(path), "{path} should be forbidden");
        }
        for path in ["/api/v1/tasks", "/chatter", "/masks", "/"] {
            assert!(!has_forbidden_segment(path), "{path} should be allowed");
        }
    }

    #[test]
    fn health_serializes_to_status_only() {
        let body = serde_json::to_string(&Health {
            status: STATUS_OK.into(),
        })
        .expect("serialize");
        assert_eq!(body, r#"{"status":"ok"}"#);
    }
}
