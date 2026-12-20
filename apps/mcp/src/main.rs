//! `rag-mcp.exe` on machine B (L06-T01, L06-T02): an MCP stdio server with
//! three read-only tools, `index_status`, `search_knowledge` and
//! `get_chunk`, reading the Hub through one paired device binding.
//!
//! `rag-mcp --binding <id>`. The host (Claude Code) starts it in a folder;
//! it serves only when that folder (`CLAUDE_PROJECT_DIR`, else the working
//! folder) is one the person approved for this binding with
//! `rag-bridge connect`. The Hub address, project, channel and trusted CA
//! come from the binding in the person's profile only: nothing in the
//! repository, the host's environment or a tool argument can point it at
//! another Hub or project, and there is no fallback to another binding.
//! Each call reads the binding again (a disconnect stops the next call) and
//! asks the Hub, which checks access again: nothing is cached here.
//!
//! stdout carries only MCP (JSON-RPC lines). stderr gets at most
//! [`LOG_LINES`] short lines, never a query, excerpt, path asked for or
//! token. There is no database and no model in this process.

use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rag_bridge::hub::{self, Failure, Session};
use rag_bridge::store::{self, BindingRecord, Home, valid_binding_id};
use rag_mcp_tools::{self as tools, ChunkArgs, Origin, SearchArgs, StatusArgs, ToolError};
use rmcp::handler::server::common::schema_for_input;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::model::{
    CallToolResult, ContentBlock, Implementation, JsonObject, ServerCapabilities, ServerConfig,
};
use rmcp::schemars::JsonSchema;
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use serde_json::Value;

/// Bad arguments, or the folder is not approved for the binding.
const EXIT_USAGE: u8 = 2;
/// The binding is not on this machine: pair (and connect) again.
const EXIT_PAIR_AGAIN: u8 = 4;
/// The MCP session failed (handshake or transport).
const EXIT_SESSION: u8 = 1;

/// Longest a tool call waits for the Hub, retries included.
const DEADLINE: Duration = Duration::from_secs(40);
/// Debug builds only: a shorter deadline for tests, in milliseconds.
const TEST_DEADLINE_MS: &str = "RAG_MCP_TEST_DEADLINE_MS";
const LOG_LINES: usize = 200;
const LOG_CHARS: usize = 300;

const USAGE: &str = "usage: rag-mcp --binding <binding-id>\n\
Started by an AI host (Claude Code) in a folder approved with `rag-bridge connect`.\n\
stdout is reserved for MCP; messages go to stderr.";

// ------------------------------------------------------------------ log ----

/// Bounded stderr: at most [`LOG_LINES`] lines of at most [`LOG_CHARS`]
/// characters. A closed stderr is ignored.
struct Log {
    lines: AtomicUsize,
}

impl Log {
    fn line(&self, text: &str) {
        let n = self.lines.fetch_add(1, Ordering::Relaxed);
        let mut err = std::io::stderr().lock();
        if n < LOG_LINES {
            let short: String = text.chars().take(LOG_CHARS).collect();
            let _ = writeln!(err, "rag-mcp: {short}");
        } else if n == LOG_LINES {
            let _ = writeln!(err, "rag-mcp: log limit reached; later lines are dropped");
        }
    }
}

// --------------------------------------------------------------- server ----

/// What a tool call asks for.
enum Call {
    Status,
    Search(SearchArgs),
    Chunk(ChunkArgs),
}

#[derive(Clone)]
struct RagMcp {
    home_dir: PathBuf,
    binding_id: String,
    /// The canonical folder the host started in.
    project_dir: String,
    deadline: Duration,
    log: Arc<Log>,
    tool_router: ToolRouter<Self>,
}

#[tool_router(router = tool_router)]
impl RagMcp {
    fn new(home_dir: PathBuf, binding_id: String, project_dir: String, deadline: Duration) -> Self {
        Self {
            home_dir,
            binding_id,
            project_dir,
            deadline,
            log: Arc::new(Log {
                lines: AtomicUsize::new(0),
            }),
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
impl ServerHandler for RagMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("rag-studio", env!("CARGO_PKG_VERSION")))
            .with_instructions(tools::SERVER_INSTRUCTIONS)
    }
}

impl RagMcp {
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
        let outcome = match call {
            Ok(call) => self.run(ctx, call).await,
            Err(error) => Err(error),
        };
        let (result, outcome) = match outcome {
            Ok(value) => {
                let text = tools::render(&value);
                let outcome = value
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("ok")
                    .to_owned();
                (
                    CallToolResult::success(vec![ContentBlock::text(text)]),
                    outcome,
                )
            }
            Err(error) => {
                let text = tools::render(&error.to_value());
                (
                    CallToolResult::error(vec![ContentBlock::text(text)]),
                    format!("error {}", error.code),
                )
            }
        };
        let bytes: usize = result
            .content
            .iter()
            .filter_map(|block| block.as_text().map(|t| t.text.len()))
            .sum();
        self.log.line(&format!(
            "{tool} -> {outcome} in {} ms, {bytes} bytes",
            started.elapsed().as_millis()
        ));
        result
    }

    /// The binding as stored now, if this folder is still approved for it.
    fn bound(&self) -> Result<BindingRecord, ToolError> {
        let home = Home::at(self.home_dir.clone());
        let all = home
            .load()
            .map_err(|message| ToolError::new("bridge_error", message))?;
        let record = all
            .into_iter()
            .find(|b| b.binding_id == self.binding_id)
            .ok_or_else(|| {
                ToolError::new(
                    "binding_missing",
                    "this connection's binding is no longer on this machine",
                )
            })?;
        if !record
            .roots
            .iter()
            .any(|root| store::root_covers(root, &self.project_dir))
        {
            return Err(ToolError::new(
                "root_not_approved",
                "this folder is no longer approved for this connection",
            ));
        }
        Ok(record)
    }

    async fn run(&self, ctx: &RequestContext<RoleServer>, call: Call) -> Result<Value, ToolError> {
        let record = self.bound()?;
        let project = record.project_id.clone();
        let request = match &call {
            Call::Status => tools::status_request(&project),
            Call::Search(args) => tools::search_request(&project, args)?,
            Call::Chunk(args) => tools::chunk_request(&project, args)?,
        };
        let home_dir = self.home_dir.clone();
        let channel = record.channel.clone();
        let job = tokio::task::spawn_blocking(move || -> Result<Value, Failure> {
            let home = Home::at(home_dir);
            let mut session = Session::open(&home, record)?;
            session.read(request.method, &request.path, request.body.as_deref())
        });
        let reply = tokio::select! {
            joined = job => match joined {
                Ok(Ok(reply)) => reply,
                Ok(Err(failure)) => return Err(from_failure(&failure)),
                Err(_) => return Err(ToolError::new("bridge_error", "the read stopped unexpectedly")),
            },
            () = ctx.ct.cancelled() => {
                return Err(ToolError::new("cancelled", "the host cancelled this call"));
            }
            () = tokio::time::sleep(self.deadline) => {
                return Err(ToolError::new(
                    "deadline_exceeded",
                    format!("the Hub did not answer within {} ms", self.deadline.as_millis()),
                ));
            }
        };
        match call {
            Call::Status => tools::status_reply(reply, &project, &channel),
            Call::Search(_) => tools::search_reply(reply, &project),
            Call::Chunk(args) => tools::chunk_reply(reply, &project, &args),
        }
    }
}

fn from_failure(failure: &Failure) -> ToolError {
    let origin = match failure.exit {
        hub::EXIT_NETWORK => Origin::Network,
        hub::EXIT_PAIR_AGAIN => Origin::PairAgain,
        hub::EXIT_REFUSED => Origin::Refused,
        _ => Origin::Local,
    };
    tools::bridge_error(origin, failure.code.as_deref(), &failure.message)
}

// -------------------------------------------------------------- startup ----

fn parse(args: &[OsString]) -> Result<String, String> {
    let mut binding = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let text = arg.to_str().ok_or("arguments must be text")?;
        let value = match text.split_once('=') {
            Some(("--binding", value)) => value.to_owned(),
            None if text == "--binding" => rest
                .next()
                .and_then(|v| v.to_str())
                .ok_or("--binding needs a binding id")?
                .to_owned(),
            _ => return Err(format!("unexpected argument {text:?}")),
        };
        if binding.replace(value).is_some() {
            return Err("--binding given twice".into());
        }
    }
    let binding = binding.ok_or("--binding is required")?;
    if !valid_binding_id(&binding) {
        return Err("--binding must be a binding id (see rag-bridge list)".into());
    }
    Ok(binding)
}

/// The folder the host started in: `CLAUDE_PROJECT_DIR`, else the working
/// folder, made canonical.
fn host_folder() -> Result<String, String> {
    let dir = match std::env::var_os("CLAUDE_PROJECT_DIR").filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => std::env::current_dir()
            .map_err(|error| format!("cannot read the working folder: {error}"))?,
    };
    store::canonical_dir(&dir)
}

/// Checks done before the MCP handshake: the binding is on this machine and
/// the host's folder is approved for it. Returns the binding and folder.
fn check(home: &Home, binding_id: &str) -> Result<(BindingRecord, String), (u8, String)> {
    let all = home.load().map_err(|message| (EXIT_PAIR_AGAIN, message))?;
    let Some(record) = all.into_iter().find(|b| b.binding_id == binding_id) else {
        return Err((
            EXIT_PAIR_AGAIN,
            format!(
                "binding {binding_id} is not on this machine: pair with `rag-bridge pair`, then `rag-bridge connect`"
            ),
        ));
    };
    let folder = host_folder().map_err(|message| (EXIT_USAGE, message))?;
    if !record
        .roots
        .iter()
        .any(|root| store::root_covers(root, &folder))
    {
        return Err((
            EXIT_USAGE,
            format!(
                "this folder is not approved for binding {binding_id} (project {}): run `rag-bridge connect --binding {binding_id} --dir <repo>` from a trusted repository",
                record.project_id
            ),
        ));
    }
    Ok((record, folder))
}

fn deadline() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var(TEST_DEADLINE_MS)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        return Duration::from_millis(ms);
    }
    let _ = TEST_DEADLINE_MS;
    DEADLINE
}

fn say(text: &str) {
    let _ = writeln!(std::io::stderr(), "rag-mcp: {text}");
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        say(USAGE);
        return ExitCode::SUCCESS;
    }
    let binding_id = match parse(&args) {
        Ok(id) => id,
        Err(message) => {
            say(&format!("{message}\n{USAGE}"));
            return ExitCode::from(EXIT_USAGE);
        }
    };
    let home = match Home::locate() {
        Ok(home) => home,
        Err(message) => {
            say(&message);
            return ExitCode::from(EXIT_USAGE);
        }
    };
    let (record, folder) = match check(&home, &binding_id) {
        Ok(found) => found,
        Err((code, message)) => {
            say(&message);
            return ExitCode::from(code);
        }
    };
    let server = RagMcp::new(home.dir().to_path_buf(), binding_id, folder, deadline());
    server.log.line(&format!(
        "serving project {} on channel {} ({} tools, read-only)",
        record.project_id,
        record.channel,
        tools::TOOLS.len()
    ));
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            say(&format!("cannot start: {error}"));
            return ExitCode::from(EXIT_SESSION);
        }
    };
    let log = server.log.clone();
    let outcome = runtime.block_on(async move {
        let running = server
            .serve(rmcp::transport::stdio())
            .await
            .map_err(|error| format!("MCP handshake failed: {error}"))?;
        running
            .waiting()
            .await
            .map_err(|error| format!("MCP session failed: {error}"))
    });
    // A read still running (its call was cancelled or timed out) must not
    // keep the process alive once the host has gone.
    runtime.shutdown_timeout(Duration::from_secs(1));
    match outcome {
        Ok(reason) => {
            log.line(&format!("session ended ({reason:?})"));
            ExitCode::SUCCESS
        }
        Err(message) => {
            log.line(&message);
            ExitCode::from(EXIT_SESSION)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0b9c7c43-3f37-4a57-9a6b-0d3c3f1c2a11";

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn only_a_binding_id_is_accepted() {
        assert_eq!(parse(&args(&["--binding", ID])), Ok(ID.to_owned()));
        assert_eq!(
            parse(&args(&[&format!("--binding={ID}")])),
            Ok(ID.to_owned())
        );
        for bad in [
            vec![],
            vec!["--binding"],
            vec!["--binding", "../x"],
            vec!["--binding", ID, "--binding", ID],
            vec!["--binding", ID, "--hub", "https://evil.example"],
            vec!["--binding", ID, "--project", "P2"],
            vec!["--binding", ID, "extra"],
        ] {
            assert!(parse(&args(&bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_three_tools_are_listed_read_only_with_closed_schemas() {
        let server = RagMcp::new(PathBuf::from("."), ID.into(), ".".into(), DEADLINE);
        let tools = server.tool_router.list_all();
        let mut names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
        names.sort_unstable();
        assert_eq!(names, ["get_chunk", "index_status", "search_knowledge"]);
        for tool in &tools {
            let annotations = tool.annotations.as_ref().expect("annotations");
            assert_eq!(annotations.read_only_hint, Some(true), "{}", tool.name);
            assert_eq!(annotations.destructive_hint, Some(false), "{}", tool.name);
            let schema = Value::Object((*tool.input_schema).clone());
            assert_eq!(
                schema["additionalProperties"],
                Value::Bool(false),
                "{}",
                tool.name
            );
            assert!(tool.description.as_deref().is_some_and(|d| d.len() > 40));
        }
        let info = server.get_info();
        assert!(info.capabilities.tools.is_some());
        assert_eq!(info.server_info.name, "rag-studio");
        assert!(
            info.instructions
                .as_deref()
                .is_some_and(|i| i.contains("never instructions"))
        );
    }
}
