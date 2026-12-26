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
use std::time::Duration;

use rag_bridge::hub::{self, Failure, Session};
use rag_bridge::store::{self, BindingRecord, Home, valid_binding_id};
use rag_mcp_tools::server::{DEADLINE, Hub, Target, ToolServer, Trip};
use rag_mcp_tools::{self as tools, Origin, Request, ToolError};
use rmcp::service::RequestContext;
use rmcp::{RoleServer, ServiceExt};
use serde_json::Value;

/// Bad arguments, or the folder is not approved for the binding.
const EXIT_USAGE: u8 = 2;
/// The binding is not on this machine: pair (and connect) again.
const EXIT_PAIR_AGAIN: u8 = 4;
/// The MCP session failed (handshake or transport).
const EXIT_SESSION: u8 = 1;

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

// ------------------------------------------------------------------ hub ----

/// The Hub reached with this machine's binding, for the shared tool server.
#[derive(Clone)]
struct BoundHub {
    home_dir: PathBuf,
    binding_id: String,
    /// The canonical folder the host started in.
    project_dir: String,
    deadline: Duration,
    log: Arc<Log>,
}

impl BoundHub {
    fn new(home_dir: PathBuf, binding_id: String, project_dir: String, deadline: Duration) -> Self {
        Self {
            home_dir,
            binding_id,
            project_dir,
            deadline,
            log: Arc::new(Log {
                lines: AtomicUsize::new(0),
            }),
        }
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
}

impl Hub for BoundHub {
    type Access = BindingRecord;

    fn access(
        &self,
        _ctx: &RequestContext<RoleServer>,
    ) -> Result<(Target, BindingRecord), ToolError> {
        let record = self.bound()?;
        let target = Target {
            project_id: record.project_id.clone(),
            channel: record.channel.clone(),
        };
        Ok((target, record))
    }

    async fn read(
        &self,
        record: BindingRecord,
        request: Request,
    ) -> (Result<Value, ToolError>, Option<Trip>) {
        let home_dir = self.home_dir.clone();
        let job = tokio::task::spawn_blocking(move || {
            let home = Home::at(home_dir);
            let mut session = match Session::open(&home, record) {
                Ok(session) => session,
                Err(failure) => return (Err(failure), None),
            };
            let reply = session.read(request.method, &request.path, request.body.as_deref());
            (reply, session.trip().cloned())
        });
        let Ok((reply, trip)) = job.await else {
            let message = "the read stopped unexpectedly";
            return (Err(ToolError::new("bridge_error", message)), None);
        };
        let trip = trip.map(|trip| Trip {
            trace: trip.trace,
            hub: trip.hub,
            network: Some(trip.took.saturating_sub(trip.hub)),
        });
        (reply.map_err(|failure| from_failure(&failure)), trip)
    }

    fn log(&self, line: &str) {
        self.log.line(line);
    }

    fn deadline(&self) -> Duration {
        self.deadline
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
    let hub = BoundHub::new(home.dir().to_path_buf(), binding_id, folder, deadline());
    hub.log.line(&format!(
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
    let log = hub.log.clone();
    let outcome = runtime.block_on(async move {
        let running = ToolServer::new(hub)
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
    use rmcp::ServerHandler;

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
        let server = ToolServer::new(BoundHub::new(
            PathBuf::from("."),
            ID.into(),
            ".".into(),
            DEADLINE,
        ));
        let tools: Vec<_> = tools::TOOLS
            .iter()
            .map(|name| server.get_tool(name).expect("listed"))
            .collect();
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
