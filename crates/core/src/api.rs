//! HTTP contract shared by the Hub router, the Web client and the tests.

use serde::{Deserialize, Serialize};

pub const HEALTH_PATH: &str = "/healthz";
pub const READY_PATH: &str = "/readyz";
pub const VERSION_PATH: &str = "/api/v1/version";
pub const API_PREFIX: &str = "/api";

/// Every route the Hub registers in L01. A router test checks that each one
/// answers and that nothing else under `/api` does.
pub const REGISTERED_ROUTES: &[&str] = &[HEALTH_PATH, READY_PATH, VERSION_PATH];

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
