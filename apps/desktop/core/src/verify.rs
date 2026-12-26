//! Checking a connection the way Claude Code uses it: start the same
//! `rag-mcp.exe --binding <id>` in the same folder, do the MCP handshake,
//! list the tools and call `index_status`. It proves the path from this
//! machine to the Hub's project; it does not prove what Claude Code does.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use rag_bridge::connect::without_window;
use rag_bridge::store::BindingRecord;
use serde::Serialize;
use serde_json::{Value, json};

use crate::problem::Problem;

/// The tools `rag-mcp` offers, all read-only.
pub const TOOLS: [&str; 3] = ["get_chunk", "index_status", "search_knowledge"];
/// The whole check: start, handshake, two calls.
pub const DEADLINE: Duration = Duration::from_secs(45);
/// Time for `rag-mcp` to leave after its input closes.
const LEAVE: Duration = Duration::from_secs(5);

/// What the check saw.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Verified {
    pub project_id: String,
    pub channel: String,
    pub tools: Vec<String>,
    pub documents: u64,
    pub fresh: bool,
    pub elapsed_ms: u64,
}

struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<Value>,
    until: Instant,
}

impl Drop for Session {
    fn drop(&mut self) {
        // Closing its input is how an MCP host ends the session.
        self.stdin = None;
        let started = Instant::now();
        while started.elapsed() < LEAVE {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn failed(message: impl Into<String>) -> Problem {
    Problem::new("mcp_check_failed", message)
}

impl Session {
    fn send(&mut self, message: &Value) -> Result<(), Problem> {
        let stdin = self.stdin.as_mut().ok_or_else(|| failed("no input"))?;
        writeln!(stdin, "{message}")
            .and_then(|()| stdin.flush())
            // It left before reading: its exit code says why.
            .map_err(|_| Problem::local("closed"))
    }

    /// The reply to request `id`, or why there is none.
    fn reply(&mut self, id: u64) -> Result<Value, Problem> {
        loop {
            let left = self.until.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(message) if message["id"] == json!(id) => {
                    return match message.get("result") {
                        Some(result) => Ok(result.clone()),
                        None => Err(failed(format!("rag-mcp refused: {}", message["error"]))),
                    };
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => {
                    return Err(Problem::new("mcp_check_timeout", "rag-mcp did not answer"));
                }
                Err(RecvTimeoutError::Disconnected) => return Err(self.left()),
            }
        }
    }

    /// `rag-mcp` ended before answering; its exit code tells why.
    fn left(&mut self) -> Problem {
        let started = Instant::now();
        let code = loop {
            match self.child.try_wait() {
                Ok(Some(status)) => break status.code(),
                Ok(None) if started.elapsed() < LEAVE => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => break None,
            }
        };
        match code {
            Some(2) => Problem::new(
                "folder_not_approved",
                "rag-mcp does not serve this folder for this binding",
            ),
            Some(4) => Problem::new("pair_again", "the binding is not on this machine"),
            other => failed(format!("rag-mcp ended early (exit {other:?})")),
        }
    }

    fn request(&mut self, id: u64, method: &str, params: &Value) -> Result<Value, Problem> {
        let sent = self.send(&json!({
            "jsonrpc": "2.0", "id": id, "method": method, "params": params,
        }));
        match sent {
            Ok(()) => self.reply(id),
            Err(_) => Err(self.left()),
        }
    }
}

/// Runs the check for one folder of a binding. `home` is the bridge's
/// folder, the same one Claude Code's `rag-mcp` uses.
pub fn verify(
    exe: &Path,
    home: &Path,
    binding: &BindingRecord,
    dir: &str,
    deadline: Duration,
) -> Result<Verified, Problem> {
    let started = Instant::now();
    if !exe.is_file() {
        return Err(Problem::new(
            "mcp_exe_missing",
            format!("{} is missing", exe.display()),
        ));
    }
    if !Path::new(dir).is_dir() {
        return Err(Problem::new(
            "folder_missing",
            format!("{dir} does not exist"),
        ));
    }
    let mut command = Command::new(exe);
    without_window(&mut command);
    let mut child = command
        .args(["--binding", &binding.binding_id])
        .current_dir(dir)
        .env("CLAUDE_PROJECT_DIR", dir)
        .env("RAG_BRIDGE_HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| failed(format!("cannot start rag-mcp: {error}")))?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take().ok_or_else(|| failed("no output"))?;
    let (out, lines) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(message) = serde_json::from_str::<Value>(&line)
                && out.send(message).is_err()
            {
                break;
            }
        }
    });
    let mut mcp = Session {
        child,
        stdin,
        lines,
        until: started + deadline,
    };

    mcp.request(
        1,
        "initialize",
        &json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "rag-studio-check", "version": env!("CARGO_PKG_VERSION") },
        }),
    )?;
    mcp.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))?;
    let listed = mcp.request(2, "tools/list", &json!({}))?;
    let mut tools: Vec<String> = listed["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect();
    tools.sort();
    if tools != TOOLS {
        return Err(failed(format!("unexpected tools: {}", tools.join(", "))));
    }
    let called = mcp.request(
        3,
        "tools/call",
        &json!({ "name": "index_status", "arguments": {} }),
    )?;
    // `rag-mcp` answers with one text block of JSON.
    let status: Value = called["content"][0]["text"]
        .as_str()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or_else(|| failed("unreadable index_status reply"))?;
    if status["status"] == "error" || called["isError"] == true {
        let text = |key: &str| status["error"][key].as_str().unwrap_or_default().to_owned();
        let code = text("code");
        return Err(Problem {
            code: if code.is_empty() {
                "mcp_check_failed".into()
            } else {
                code
            },
            message: text("message"),
        });
    }
    let project_id = status["project_id"].as_str().unwrap_or_default().to_owned();
    if project_id != binding.project_id {
        return Err(Problem::new(
            "wrong_project",
            "the connection answered for another project",
        ));
    }
    Ok(Verified {
        project_id,
        channel: status["channel"].as_str().unwrap_or_default().to_owned(),
        tools,
        documents: status["documents"].as_u64().unwrap_or_default(),
        fresh: status["fresh"] == true,
        elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    })
}
