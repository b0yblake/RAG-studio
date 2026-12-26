//! The MCP server both transports serve (L06 stdio, L09 HTTPS): the same
//! three tools, descriptions, schemas, limits, deadline, cancellation and
//! typed errors. A transport brings a [`Hub`]: which project the caller may
//! read, and how one read reaches the Hub. No transport here.

use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rmcp::handler::server::common::schema_for_input;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::model::{
    CallToolResult, ContentBlock, Implementation, JsonObject, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde_json::Value;

use crate::{self as tools, ChunkArgs, Request, SearchArgs, StatusArgs, ToolError};

/// Longest a tool call waits for the Hub, retries included.
pub const DEADLINE: Duration = Duration::from_secs(40);

/// What the caller of one tool call reads, decided by its credential or
/// binding, never by an argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub project_id: String,
    pub channel: String,
}

/// How a transport reaches the Hub.
pub trait Hub: Clone + Send + Sync + 'static {
    /// The access of one call, resolved again for every call.
    type Access: Send + 'static;

    fn access(&self, ctx: &RequestContext<RoleServer>)
    -> Result<(Target, Self::Access), ToolError>;

    /// One read with that access, and how the trip to the Hub went when
    /// the Hub answered. Dropped when the call is cancelled or runs out of
    /// time.
    fn read(
        &self,
        access: Self::Access,
        request: Request,
    ) -> impl Future<Output = (Result<Value, ToolError>, Option<Trip>)> + Send;

    /// One line per call: tool, outcome, time and size. Never arguments or
    /// content.
    fn log(&self, line: &str);

    fn deadline(&self) -> Duration {
        DEADLINE
    }
}

/// The trip of one read, for the log line: the Hub's name for it, so that
/// both logs can be read together, and where the time went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trip {
    pub trace: String,
    pub hub: Duration,
    /// What the client waited beyond the Hub's own time: the network. None
    /// inside the Hub.
    pub network: Option<Duration>,
}

impl std::fmt::Display for Trip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        write!(f, "; trace {}, Hub {:.1} ms", self.trace, ms(self.hub))?;
        match self.network {
            Some(network) => write!(f, ", network {:.1} ms", ms(network)),
            None => Ok(()),
        }
    }
}

/// What a tool call asks for.
enum Call {
    Status,
    Search(SearchArgs),
    Chunk(ChunkArgs),
}

#[derive(Clone)]
pub struct ToolServer<H> {
    hub: H,
    tool_router: ToolRouter<Self>,
}

#[tool_router(router = tool_router)]
impl<H: Hub> ToolServer<H> {
    pub fn new(hub: H) -> Self {
        Self {
            hub,
            tool_router: Self::tool_router(),
        }
    }

    // Arguments are read by `tools::parse`, not by rmcp's `Parameters`, so an
    // unknown field gives the same typed `invalid_argument` JSON as any
    // other bad argument; the schemas are the same types'.

    #[tool(
        name = "index_status",
        description = tools::STATUS_DESCRIPTION,
        input_schema = input_schema::<StatusArgs>(),
        annotations(
            title = "RAG Studio index status",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn index_status(
        &self,
        args: JsonObject,
        ctx: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let call = tools::parse::<StatusArgs>(args).map(|_| Call::Status);
        Ok(self.call(tools::STATUS_TOOL, &ctx, call).await)
    }

    #[tool(
        name = "search_knowledge",
        description = tools::SEARCH_DESCRIPTION,
        input_schema = input_schema::<SearchArgs>(),
        annotations(
            title = "Search RAG Studio knowledge",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn search_knowledge(
        &self,
        args: JsonObject,
        ctx: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let call = tools::parse::<SearchArgs>(args).map(Call::Search);
        Ok(self.call(tools::SEARCH_TOOL, &ctx, call).await)
    }

    #[tool(
        name = "get_chunk",
        description = tools::CHUNK_DESCRIPTION,
        input_schema = input_schema::<ChunkArgs>(),
        annotations(
            title = "Read a RAG Studio chunk",
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn get_chunk(
        &self,
        args: JsonObject,
        ctx: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let call = tools::parse::<ChunkArgs>(args).map(Call::Chunk);
        Ok(self.call(tools::CHUNK_TOOL, &ctx, call).await)
    }
}

/// The input schema of a tool's argument type (closed: no extra field).
fn input_schema<T: JsonSchema + std::any::Any>() -> Arc<JsonObject> {
    schema_for_input::<T>()
        .unwrap_or_else(|error| panic!("{}: {error}", std::any::type_name::<T>()))
}

#[tool_handler(router = self.tool_router)]
impl<H: Hub> ServerHandler for ToolServer<H> {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("rag-studio", env!("CARGO_PKG_VERSION")))
            .with_instructions(tools::SERVER_INSTRUCTIONS)
    }
}

impl<H: Hub> ToolServer<H> {
    /// Runs one call and turns it into the tool result: the Hub's JSON, or
    /// a typed error marked `isError`. Logs the tool, the outcome code, the
    /// time and the reply size; never the arguments or the content.
    async fn call(
        &self,
        tool: &str,
        ctx: &RequestContext<RoleServer>,
        call: Result<Call, ToolError>,
    ) -> CallToolResult {
        let started = Instant::now();
        let mut trip = None;
        let outcome = match call {
            Ok(call) => self.run(ctx, call, &mut trip).await,
            Err(error) => Err(error),
        };
        let (text, failed, outcome) = match outcome {
            Ok(value) => {
                let status = value.get("status").and_then(Value::as_str);
                let outcome = status.unwrap_or("ok").to_owned();
                (tools::render(&value), false, outcome)
            }
            Err(error) => (
                tools::render(&error.to_value()),
                true,
                format!("error {}", error.code),
            ),
        };
        self.hub.log(&format!(
            "{tool} -> {outcome} in {:.1} ms, {} bytes{}",
            started.elapsed().as_secs_f64() * 1000.0,
            text.len(),
            trip.map(|trip| trip.to_string()).unwrap_or_default()
        ));
        let content = vec![ContentBlock::text(text)];
        if failed {
            CallToolResult::error(content)
        } else {
            CallToolResult::success(content)
        }
    }

    async fn run(
        &self,
        ctx: &RequestContext<RoleServer>,
        call: Call,
        trip: &mut Option<Trip>,
    ) -> Result<Value, ToolError> {
        let (target, access) = self.hub.access(ctx)?;
        let project = &target.project_id;
        let request = match &call {
            Call::Status => tools::status_request(project),
            Call::Search(args) => tools::search_request(project, args)?,
            Call::Chunk(args) => tools::chunk_request(project, args)?,
        };
        let deadline = self.hub.deadline();
        let reply = tokio::select! {
            (reply, went) = self.hub.read(access, request) => {
                *trip = went;
                reply?
            }
            () = ctx.ct.cancelled() => {
                return Err(ToolError::new("cancelled", "the host cancelled this call"));
            }
            () = tokio::time::sleep(deadline) => {
                return Err(ToolError::new(
                    "deadline_exceeded",
                    format!("the Hub did not answer within {} ms", deadline.as_millis()),
                ));
            }
        };
        match call {
            Call::Status => tools::status_reply(reply, project, &target.channel),
            Call::Search(_) => tools::search_reply(reply, project),
            Call::Chunk(args) => tools::chunk_reply(reply, project, &args),
        }
    }
}
