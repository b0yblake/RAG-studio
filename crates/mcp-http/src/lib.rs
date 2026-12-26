//! MCP over HTTPS for the Hub (L09, ADR 0003): the three read-only tools of
//! `rag-mcp-tools` on Streamable HTTP, and what the Hub needs to be an OAuth
//! resource server.
//!
//! The transport is stateless. No `Mcp-Session-Id` is ever issued, and one
//! that arrives is ignored: every request stands on its own access token,
//! checked before this crate's [`service`] sees it. Closing the connection
//! cancels the call. A reply is one JSON body; there is no event stream to
//! keep open.
//!
//! [`resource`] describes the protected resource and the challenges,
//! [`issuer`] fetches the identity provider's signing keys, [`token`] checks
//! an access token. Accounts, projects and channels stay with the Hub.

use std::sync::Arc;

use rag_mcp_tools::server::{Hub, ToolServer};
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};

pub mod issuer;
pub mod resource;
pub mod token;

/// Largest JSON-RPC request: a query is at most 512 characters.
pub const MAX_REQUEST_BYTES: usize = 64 * 1024;

pub type McpService<H> = StreamableHttpService<ToolServer<H>, NeverSessionManager>;

/// The MCP endpoint. The caller has already checked the `Host`, the
/// `Origin` and the access token, and put what `hub` needs to know about
/// the caller into the request's extensions.
pub fn service<H: Hub>(hub: H) -> McpService<H> {
    let server = ToolServer::new(hub);
    StreamableHttpService::new(
        move || Ok(server.clone()),
        Arc::new(NeverSessionManager::default()),
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_max_request_body_bytes(MAX_REQUEST_BYTES)
            .disable_allowed_hosts()
            .disable_allowed_origins(),
    )
}
