//! The Hub as an OAuth protected resource (RFC 9728): one resource per
//! project, its metadata document and the `WWW-Authenticate` challenges.

use http::HeaderValue;
use serde::Serialize;

/// The one scope: read status, search results and chunks of a project the
/// person may read. It never widens what the Hub's own rules allow.
pub const SCOPE: &str = "rag:read";

/// `/mcp/projects/{project_id}`.
pub const MCP_PREFIX: &str = "/mcp/projects/";
/// RFC 9728 puts the resource's path after the well-known name.
pub const METADATA_PREFIX: &str = "/.well-known/oauth-protected-resource/mcp/projects/";

/// One project's MCP endpoint as clients and tokens name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resource {
    /// The endpoint URL: also the audience a token must carry.
    pub url: String,
    metadata_url: String,
}

#[derive(Debug, Serialize)]
pub struct Metadata<'a> {
    resource: &'a str,
    authorization_servers: [&'a str; 1],
    scopes_supported: [&'a str; 1],
    bearer_methods_supported: [&'a str; 1],
    resource_name: &'a str,
}

/// Why a request is challenged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Challenge {
    /// No access token was sent: no error to name (RFC 6750 section 3.1).
    Missing,
    /// The token does not work here; `0` says why, in the Hub's codes.
    Invalid(&'static str),
    /// The token lacks [`SCOPE`].
    Scope,
}

impl Resource {
    /// `base_url` is the Hub's own origin from its configuration.
    /// `None` when `project_id` could not be an id: it never reaches a
    /// header or a URL.
    pub fn new(base_url: &str, project_id: &str) -> Option<Self> {
        let ok = (1..=64).contains(&project_id.len())
            && project_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
        ok.then(|| Self {
            url: format!("{base_url}{MCP_PREFIX}{project_id}"),
            metadata_url: format!("{base_url}{METADATA_PREFIX}{project_id}"),
        })
    }

    pub fn metadata<'a>(&'a self, issuer: &'a str) -> Metadata<'a> {
        Metadata {
            resource: &self.url,
            authorization_servers: [issuer],
            scopes_supported: [SCOPE],
            bearer_methods_supported: ["header"],
            resource_name: "RAG Studio",
        }
    }

    /// The `WWW-Authenticate` value that sends a client to the metadata.
    pub fn challenge(&self, why: Challenge) -> HeaderValue {
        let mut value = format!(
            "Bearer resource_metadata=\"{}\", scope=\"{SCOPE}\"",
            self.metadata_url
        );
        match why {
            Challenge::Missing => {}
            Challenge::Invalid(code) => {
                value.push_str(&format!(
                    ", error=\"invalid_token\", error_description=\"{code}\""
                ));
            }
            Challenge::Scope => value.push_str(", error=\"insufficient_scope\""),
        }
        HeaderValue::from_str(&value).unwrap_or_else(|_| HeaderValue::from_static("Bearer"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_project_is_its_own_resource_and_points_to_its_metadata() {
        let p1 = Resource::new("https://rag.lab.test", "p-1").expect("resource");
        assert_eq!(p1.url, "https://rag.lab.test/mcp/projects/p-1");
        let json = serde_json::to_value(p1.metadata("https://idp.lab.test/realm")).expect("json");
        assert_eq!(json["resource"], p1.url);
        assert_eq!(
            json["authorization_servers"],
            serde_json::json!(["https://idp.lab.test/realm"])
        );
        assert_eq!(json["scopes_supported"], serde_json::json!(["rag:read"]));

        let text = |why| {
            p1.challenge(why)
                .to_str()
                .expect("printable challenge")
                .to_owned()
        };
        let missing = text(Challenge::Missing);
        assert!(missing.starts_with(
            "Bearer resource_metadata=\"https://rag.lab.test/.well-known/oauth-protected-resource/mcp/projects/p-1\""
        ));
        assert!(!missing.contains("error="), "{missing}");
        assert!(text(Challenge::Invalid("token_expired")).contains("error=\"invalid_token\""));
        assert!(text(Challenge::Scope).contains("error=\"insufficient_scope\""));
    }

    #[test]
    fn an_id_that_could_break_a_header_or_a_url_is_no_resource() {
        for bad in [
            "",
            "a b",
            "a\"b",
            "a/b",
            "..",
            "a\r\nX: 1",
            "é",
            &"x".repeat(65),
        ] {
            assert!(
                Resource::new("https://rag.lab.test", bad).is_none(),
                "{bad:?}"
            );
        }
    }
}
