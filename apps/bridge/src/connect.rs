//! Connecting this device's binding to Claude Code in one folder, and
//! disconnecting it (L06-T03, PLAN 4.4).
//!
//! `connect` shows what it would do (local scope, the `rag-mcp.exe` path,
//! the binding id, the exact command) and changes nothing without
//! `--apply`. With it, the folder is approved for the binding and the
//! server registered with `claude mcp add --scope local --transport stdio
//! <name> -- <rag-mcp.exe> --binding <id>`, run in that folder as an
//! argument array: never a shell string, never `--scope project` (which
//! writes `.mcp.json` into the repository), never a token. A name already
//! used by another server is left alone, so connecting twice changes
//! nothing else. Only a binding on the `claude_cloud` channel is connected
//! (Claude Code sends tool results to a cloud model), and a folder reaches a
//! project through one binding only.
//!
//! `disconnect` removes the entry only when it is the one `connect` made
//! (same exe, same binding), takes the folder off the binding and, when no
//! approved folder is left, revokes the binding at the Hub with its own
//! credential and forgets it on this machine.
//!
//! The Claude Code CLI is `--claude`, else `claude` on PATH, else the copy
//! inside the VS Code extension. Without one, the exact command is shown
//! for the person to run.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::hub::{EXIT_PAIR_AGAIN, Failure};
use crate::store::{self, BindingRecord, Home};

pub const DEFAULT_NAME: &str = "rag-studio";
/// The only channel `connect` accepts for Claude Code (ADR 0008 section 7).
pub const CLAUDE_CHANNEL: &str = "claude_cloud";
/// Longest a `claude` command may run (`mcp get` may start the server to
/// check it).
const CLAUDE_TIMEOUT: Duration = Duration::from_secs(60);
const EXTENSION_PREFIX: &str = "anthropic.claude-code-";

/// What one CLI run gave back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// The Claude Code CLI, behind a trait so tests can use a fake one.
pub trait ClaudeCli {
    fn path(&self) -> &Path;
    /// Runs `claude <args>` in `cwd`, arguments passed as an array.
    fn run(&self, args: &[String], cwd: &Path) -> Result<Ran, String>;
}

/// The real CLI, as a child process with a time limit.
pub struct ClaudeExe {
    path: PathBuf,
    windowless: bool,
}

impl ClaudeExe {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            windowless: false,
        }
    }

    /// For a caller without a console (the desktop app): the CLI gets a
    /// console without a window instead of opening one on the screen.
    pub fn windowless(path: PathBuf) -> Self {
        Self {
            path,
            windowless: true,
        }
    }
}

/// Windows: a console program started by a windowed one opens no window.
pub fn without_window(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

impl ClaudeCli for ClaudeExe {
    fn path(&self) -> &Path {
        &self.path
    }

    fn run(&self, args: &[String], cwd: &Path) -> Result<Ran, String> {
        let mut command = Command::new(&self.path);
        if self.windowless {
            without_window(&mut command);
        }
        command.args(args).current_dir(cwd);
        run_to_end(command, CLAUDE_TIMEOUT)
    }
}

/// Runs `command` without input and collects what it says; ended when it
/// takes longer than `limit`.
pub fn run_to_end(mut command: Command, limit: Duration) -> Result<Ran, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot run {name}: {error}"))?;
    let pipe = |mut reader: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = reader.read_to_end(&mut text);
            String::from_utf8_lossy(&text).into_owned()
        })
    };
    let out = pipe(Box::new(child.stdout.take().ok_or("no stdout")?));
    let err = pipe(Box::new(child.stderr.take().ok_or("no stderr")?));
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            break status;
        }
        if started.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "{name} did not finish within {} s",
                limit.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    Ok(Ran {
        code: status.code(),
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    })
}

// ------------------------------------------------------------ discovery ----

/// The Claude Code CLI: `explicit`, else `claude.exe`/`claude.cmd` on
/// `path_var`, else the newest `claude.exe` inside a VS Code extension
/// under `profile` (`.vscode` or `.vscode-insiders`).
pub fn find_claude(
    explicit: Option<&Path>,
    path_var: Option<OsString>,
    profile: Option<PathBuf>,
) -> Result<Option<PathBuf>, String> {
    if let Some(path) = explicit {
        return if path.is_file() {
            Ok(Some(path.to_path_buf()))
        } else {
            Err(format!("--claude: {} is not a file", path.display()))
        };
    }
    if let Some(var) = path_var {
        for dir in std::env::split_paths(&var) {
            for name in ["claude.exe", "claude.cmd"] {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Ok(Some(candidate));
                }
            }
        }
    }
    let Some(profile) = profile else {
        return Ok(None);
    };
    let mut best: Option<(Vec<u64>, PathBuf)> = None;
    for root in [".vscode", ".vscode-insiders"] {
        let Ok(entries) = std::fs::read_dir(profile.join(root).join("extensions")) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(rest) = name.strip_prefix(EXTENSION_PREFIX) else {
                continue;
            };
            let version: Vec<u64> = rest
                .split('-')
                .next()
                .unwrap_or_default()
                .split('.')
                .map_while(|part| part.parse().ok())
                .collect();
            let exe = entry
                .path()
                .join("resources")
                .join("native-binary")
                .join("claude.exe");
            if !version.is_empty()
                && exe.is_file()
                && best.as_ref().is_none_or(|(seen, _)| version > *seen)
            {
                best = Some((version, exe));
            }
        }
    }
    Ok(best.map(|(_, exe)| exe))
}

// -------------------------------------------------------------- entries ----

/// What `claude mcp get <name>` shows for a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// No server by that name.
    Absent,
    /// The entry `connect` makes: this exe, this binding.
    Ours,
    /// Another server, or one this tool cannot recognise: never touched.
    Other(String),
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn same_path(a: &str, b: &str) -> bool {
    let clean = |s: &str| s.trim().trim_matches('"').replace('/', "\\");
    if cfg!(windows) {
        clean(a).eq_ignore_ascii_case(&clean(b))
    } else {
        clean(a) == clean(b)
    }
}

/// Reads the `Command:` and `Args:` lines of `claude mcp get`.
pub fn classify(ran: &Ran, exe: &str, binding_id: &str) -> Entry {
    if ran.code != Some(0) {
        return Entry::Absent;
    }
    let field = |key: &str| {
        ran.stdout
            .lines()
            .find_map(|line| line.trim().strip_prefix(key).map(|v| v.trim().to_owned()))
    };
    match (field("Command:"), field("Args:")) {
        (Some(command), Some(args))
            if same_path(&command, exe)
                && args.split_whitespace().collect::<Vec<_>>() == ["--binding", binding_id] =>
        {
            Entry::Ours
        }
        (Some(command), _) => Entry::Other(command),
        _ => Entry::Other("an entry this tool cannot read".into()),
    }
}

pub fn get_args(name: &str) -> Vec<String> {
    ["mcp", "get", name].map(str::to_owned).to_vec()
}

pub fn add_args(name: &str, exe: &str, binding_id: &str) -> Vec<String> {
    [
        "mcp",
        "add",
        "--scope",
        "local",
        "--transport",
        "stdio",
        name,
        "--",
        exe,
        "--binding",
        binding_id,
    ]
    .map(str::to_owned)
    .to_vec()
}

pub fn remove_args(name: &str) -> Vec<String> {
    ["mcp", "remove", "--scope", "local", name]
        .map(str::to_owned)
        .to_vec()
}

/// A command line to show a person (PowerShell quoting); the CLI itself is
/// always run with the argument array.
pub fn shown(program: &str, args: &[String]) -> String {
    std::iter::once(program)
        .chain(args.iter().map(String::as_str))
        .map(|part| {
            if part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.:\\/".contains(&b))
            {
                part.to_owned()
            } else {
                format!("'{}'", part.replace('\'', "''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn short(text: &str) -> String {
    text.trim().chars().take(400).collect()
}

// -------------------------------------------------------------- connect ----

pub struct Target<'a> {
    pub binding: &'a BindingRecord,
    /// Canonical folder.
    pub dir: &'a str,
    pub name: &'a str,
    /// Canonical path of `rag-mcp.exe`.
    pub exe: &'a str,
}

fn claude_failed(what: &str, ran: &Ran) -> Failure {
    Failure::local(format!(
        "claude {what} failed (exit {}): {}",
        ran.code.map_or_else(|| "none".into(), |c| c.to_string()),
        short(&ran.stderr)
    ))
}

/// The preview `connect` prints without `--apply`.
pub fn preview(target: &Target<'_>, claude: Option<&Path>) -> Value {
    let args = add_args(target.name, target.exe, &target.binding.binding_id);
    let program = claude.map_or_else(|| "claude".to_owned(), |p| p.display().to_string());
    json!({
        "status": "preview",
        "scope": "local",
        "name": target.name,
        "dir": target.dir,
        "exe": target.exe,
        "exe_exists": Path::new(target.exe).is_file(),
        "binding_id": target.binding.binding_id,
        "project_id": target.binding.project_id,
        "channel": target.binding.channel,
        "claude": claude.map(|p| p.display().to_string()),
        "command": std::iter::once(program.clone()).chain(args.iter().cloned()).collect::<Vec<_>>(),
        "command_line": shown(&program, &args),
        "warnings": channel_problem(target.binding).into_iter().collect::<Vec<_>>(),
        "note": "nothing was changed; run again with --apply, in a repository you trust",
    })
}

/// Claude Code sends tool results to a cloud model: only a binding on the
/// cloud channel may be connected (ADR 0001 section 4: `internal_only`
/// documents never reach a cloud channel).
fn channel_problem(binding: &BindingRecord) -> Option<String> {
    (binding.channel != CLAUDE_CHANNEL).then(|| {
        format!(
            "this binding is on channel \"{}\", for an AI running inside the LAN; Claude Code sends tool results to a cloud model, so it needs a binding paired on channel \"{CLAUDE_CHANNEL}\" (the project admin opens that channel and shares each allowed document)",
            binding.channel
        )
    })
}

/// The binding is on the Claude channel, the exe exists, and no other
/// binding of the same project is approved for this folder (PLAN 4.4: one
/// route per project).
fn ready(home: &Home, target: &Target<'_>) -> Result<(), Failure> {
    if let Some(problem) = channel_problem(target.binding) {
        return Err(Failure::coded(
            "channel_not_claude",
            format!("{problem}; nothing was changed"),
        ));
    }
    if !Path::new(target.exe).is_file() {
        return Err(Failure {
            code: Some("mcp_exe_missing".into()),
            ..Failure::usage(format!(
                "{} is missing: install rag-mcp.exe next to rag-bridge.exe or give --mcp-exe",
                target.exe
            ))
        });
    }
    let records = home.load().map_err(Failure::local)?;
    if let Some(other) = records.iter().find(|record| {
        record.binding_id != target.binding.binding_id
            && record.project_id == target.binding.project_id
            && record
                .roots
                .iter()
                .any(|root| store::root_covers(root, target.dir))
    }) {
        return Err(Failure::coded(
            "folder_already_routed",
            format!(
                "this folder already reaches project {} through binding {}: disconnect that one first (one route per project); nothing was changed",
                other.project_id, other.binding_id
            ),
        ));
    }
    Ok(())
}

/// Without the Claude Code CLI: approves the folder and shows the command
/// for the person to run in it.
pub fn approve_only(home: &Home, target: &Target<'_>) -> Result<Value, Failure> {
    ready(home, target)?;
    let added_root = approve_root(home, &target.binding.binding_id, target.dir)?;
    let args = add_args(target.name, target.exe, &target.binding.binding_id);
    Ok(json!({
        "status": "folder_approved",
        "scope": "local",
        "name": target.name,
        "dir": target.dir,
        "binding_id": target.binding.binding_id,
        "root_added": added_root,
        "command_line": shown("claude", &args),
        "note": "Claude Code CLI not found: run this command in the folder, or give --claude",
    }))
}

/// Approves the folder and registers the server, unless the name is taken.
pub fn apply(home: &Home, target: &Target<'_>, claude: &dyn ClaudeCli) -> Result<Value, Failure> {
    ready(home, target)?;
    let dir = Path::new(target.dir);
    let binding_id = &target.binding.binding_id;
    let before = claude
        .run(&get_args(target.name), dir)
        .map_err(Failure::local)?;
    let entry = classify(&before, target.exe, binding_id);
    if let Entry::Other(what) = &entry {
        return Err(Failure::coded(
            "name_taken",
            format!(
                "a server named \"{}\" is already configured for this folder ({what}); nothing was changed: choose another --name",
                target.name
            ),
        ));
    }
    let added_root = approve_root(home, binding_id, target.dir)?;
    if entry == Entry::Ours {
        return Ok(json!({
            "status": "already_connected",
            "name": target.name,
            "dir": target.dir,
            "binding_id": binding_id,
            "root_added": added_root,
        }));
    }
    let args = add_args(target.name, target.exe, binding_id);
    let added = claude.run(&args, dir);
    let failure = match &added {
        Ok(ran) if ran.code == Some(0) => None,
        Ok(ran) => Some(claude_failed("mcp add", ran)),
        Err(message) => Some(Failure::local(message.clone())),
    };
    if let Some(failure) = failure {
        if added_root {
            let _ = release_root(home, binding_id, target.dir);
        }
        return Err(failure);
    }
    let after = claude
        .run(&get_args(target.name), dir)
        .map_err(Failure::local)?;
    Ok(json!({
        "status": "connected",
        "scope": "local",
        "name": target.name,
        "dir": target.dir,
        "exe": target.exe,
        "binding_id": binding_id,
        "project_id": target.binding.project_id,
        "verified": classify(&after, target.exe, binding_id) == Entry::Ours,
        "next": "open a new Claude Code conversation in this folder and check /mcp",
    }))
}

/// Adds `dir` to the binding's roots; `true` when it was not there.
fn approve_root(home: &Home, binding_id: &str, dir: &str) -> Result<bool, Failure> {
    let dir = dir.to_owned();
    home.update(binding_id, |record| {
        if record.roots.iter().any(|root| same_path(root, &dir)) {
            false
        } else {
            record.roots.push(dir);
            true
        }
    })
    .map_err(Failure::local)?
    .ok_or_else(|| Failure::pair_again(None, "this binding is not on this device"))
}

/// Removes `dir` from the binding's roots; returns the roots left, or
/// `None` when the binding is not stored.
fn release_root(home: &Home, binding_id: &str, dir: &str) -> Result<Option<usize>, Failure> {
    home.update(binding_id, |record| {
        record.roots.retain(|root| !same_path(root, dir));
        record.roots.len()
    })
    .map_err(Failure::local)
}

// ----------------------------------------------------------- disconnect ----

/// How the Hub answered a revocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Revoked {
    Now,
    /// Already unusable at the Hub (revoked or expired).
    Already(String),
}

pub struct Disconnect<'a> {
    pub binding_id: &'a str,
    pub dir: &'a str,
    pub name: &'a str,
    pub exe: &'a str,
    /// Keep the binding even when no folder is left.
    pub keep_binding: bool,
}

/// Removes our entry (only ours), releases the folder and, with no folder
/// left, revokes at the Hub (`revoke`) and forgets the binding.
pub fn disconnect(
    home: &Home,
    request: &Disconnect<'_>,
    claude: Option<&dyn ClaudeCli>,
    revoke: &mut dyn FnMut(&BindingRecord) -> Result<Revoked, Failure>,
) -> Result<Value, Failure> {
    let dir = Path::new(request.dir);
    let entry = match claude {
        None => json!({
            "result": "manual",
            "command_line": shown("claude", &remove_args(request.name)),
            "note": "Claude Code CLI not found: run this in the folder if the entry exists",
        }),
        Some(cli) => {
            let found = cli
                .run(&get_args(request.name), dir)
                .map_err(Failure::local)?;
            match classify(&found, request.exe, request.binding_id) {
                Entry::Absent => json!({ "result": "not_found" }),
                Entry::Other(what) => json!({
                    "result": "left_alone",
                    "note": format!("\"{}\" here is not the entry rag-bridge made ({what})", request.name),
                }),
                Entry::Ours => {
                    let ran = cli
                        .run(&remove_args(request.name), dir)
                        .map_err(Failure::local)?;
                    if ran.code != Some(0) {
                        return Err(claude_failed("mcp remove", &ran));
                    }
                    json!({ "result": "removed" })
                }
            }
        }
    };
    let record = home
        .load()
        .map_err(Failure::local)?
        .into_iter()
        .find(|b| b.binding_id == request.binding_id);
    let Some(record) = record else {
        return Ok(json!({
            "status": "disconnected",
            "entry": entry,
            "binding": "not_on_this_device",
        }));
    };
    let left = release_root(home, request.binding_id, request.dir)?.unwrap_or(0);
    if left > 0 || request.keep_binding {
        return Ok(json!({
            "status": "disconnected",
            "entry": entry,
            "binding": "kept",
            "folders_left": left,
            "note": "the binding stays active for its other folders; disconnect them too, or revoke it on the AI connections page",
        }));
    }
    let hub = match revoke(&record) {
        Ok(Revoked::Now) => "revoked".to_owned(),
        Ok(Revoked::Already(code)) => format!("already_unusable ({code})"),
        Err(failure) => {
            return Err(Failure {
                message: format!(
                    "the entry and folder were released, but the binding could not be revoked at the Hub ({}): run disconnect again, or revoke it on the AI connections page",
                    failure.message
                ),
                ..failure
            });
        }
    };
    home.remove(request.binding_id).map_err(Failure::local)?;
    Ok(json!({
        "status": "disconnected",
        "entry": entry,
        "hub": hub,
        "binding": "forgotten",
    }))
}

/// Revocation result from a bridge failure: a credential the Hub already
/// refuses counts as done; anything else is reported.
pub fn revoked_from(result: Result<Value, Failure>) -> Result<Revoked, Failure> {
    match result {
        Ok(_) => Ok(Revoked::Now),
        Err(Failure {
            exit: EXIT_PAIR_AGAIN,
            code: Some(code),
            ..
        }) if matches!(
            code.as_str(),
            "credential_revoked" | "credential_expired" | "invalid_credential"
        ) =>
        {
            Ok(Revoked::Already(code))
        }
        Err(failure) => Err(failure),
    }
}

/// The canonical folder for `--dir` (default: the working folder).
pub fn folder(dir: Option<&Path>) -> Result<String, Failure> {
    let dir = match dir {
        Some(dir) => dir.to_path_buf(),
        None => std::env::current_dir()
            .map_err(|error| Failure::local(format!("cannot read the working folder: {error}")))?,
    };
    store::canonical_dir(&dir).map_err(Failure::usage)
}

/// `rag-mcp.exe`: `explicit`, else next to this executable.
pub fn mcp_exe(explicit: Option<&Path>) -> Result<String, Failure> {
    let path = match explicit {
        Some(path) => path.to_path_buf(),
        None => std::env::current_exe()
            .map_err(|error| Failure::local(format!("cannot find this program: {error}")))?
            .with_file_name(if cfg!(windows) {
                "rag-mcp.exe"
            } else {
                "rag-mcp"
            }),
    };
    let full = std::path::absolute(&path).map_err(|error| Failure::local(error.to_string()))?;
    let text = full.to_string_lossy().into_owned();
    Ok(text
        .strip_prefix(r"\\?\")
        .map_or(text.clone(), str::to_owned))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use super::*;
    use crate::hub::EXIT_NETWORK;

    const ID: &str = "0b9c7c43-3f37-4a57-9a6b-0d3c3f1c2a11";
    const OTHER_ID: &str = "1b9c7c43-3f37-4a57-9a6b-0d3c3f1c2a12";

    /// (lower-cased folder, server name) → (command, args).
    type Entries = BTreeMap<(String, String), (String, Vec<String>)>;

    /// Local-scope entries per folder, like `~/.claude.json`, and every call.
    #[derive(Default)]
    struct FakeClaude {
        entries: RefCell<Entries>,
        calls: RefCell<Vec<(Vec<String>, String)>>,
        fail_add: bool,
    }

    impl FakeClaude {
        fn put(&self, dir: &str, name: &str, command: &str, args: &[&str]) {
            self.entries.borrow_mut().insert(
                (dir.to_lowercase(), name.to_owned()),
                (
                    command.to_owned(),
                    args.iter().map(|a| (*a).to_owned()).collect(),
                ),
            );
        }
    }

    impl ClaudeCli for FakeClaude {
        fn path(&self) -> &Path {
            Path::new("claude.exe")
        }

        fn run(&self, args: &[String], cwd: &Path) -> Result<Ran, String> {
            let dir = cwd.to_string_lossy().to_lowercase();
            self.calls
                .borrow_mut()
                .push((args.to_vec(), cwd.to_string_lossy().into_owned()));
            let ok = |stdout: String| Ran {
                code: Some(0),
                stdout,
                stderr: String::new(),
            };
            let fail = |stderr: String| Ran {
                code: Some(1),
                stdout: String::new(),
                stderr,
            };
            let a: Vec<&str> = args.iter().map(String::as_str).collect();
            let mut entries = self.entries.borrow_mut();
            Ok(match a.as_slice() {
                ["mcp", "get", name] => match entries.get(&(dir, (*name).to_owned())) {
                    Some((command, args)) => ok(format!(
                        "{name}:\n  Scope: Local config (private to you in this project)\n  Status: ✓ Connected\n  Type: stdio\n  Command: {command}\n  Args: {}\n  Environment:\n\nTo remove this server, run: claude mcp remove \"{name}\" -s local\n",
                        args.join(" ")
                    )),
                    None => fail(format!("No MCP server found with name: {name}")),
                },
                [
                    "mcp",
                    "add",
                    "--scope",
                    "local",
                    "--transport",
                    "stdio",
                    name,
                    "--",
                    command,
                    rest @ ..,
                ] => {
                    let entry = entries.entry((dir, (*name).to_owned()));
                    match entry {
                        _ if self.fail_add => fail("boom".into()),
                        std::collections::btree_map::Entry::Occupied(_) => {
                            fail(format!("MCP server {name} already exists in local config"))
                        }
                        std::collections::btree_map::Entry::Vacant(slot) => {
                            slot.insert((
                                (*command).to_owned(),
                                rest.iter().map(|s| (*s).to_owned()).collect(),
                            ));
                            ok(format!("Added stdio MCP server {name}"))
                        }
                    }
                }
                ["mcp", "remove", "--scope", "local", name] => {
                    match entries.remove(&(dir, (*name).to_owned())) {
                        Some(_) => ok(format!("Removed MCP server {name}")),
                        None => fail(format!("No MCP server found with name: {name}")),
                    }
                }
                _ => fail(format!("unexpected: {a:?}")),
            })
        }
    }

    fn record(id: &str) -> BindingRecord {
        BindingRecord {
            purpose: store::Purpose::Read,
            binding_id: id.into(),
            hub: "https://hub.lab.internal:8443".into(),
            project_id: "P1".into(),
            project_name: None,
            channel: CLAUDE_CHANNEL.into(),
            device_name: "B-PC".into(),
            device_label: "Laptop B".into(),
            ca_file: None,
            resolve: None,
            access_expires_at: "x".into(),
            refresh_expires_at: "y".into(),
            roots: Vec::new(),
        }
    }

    struct Setup {
        _tmp: tempfile::TempDir,
        home: Home,
        repo: String,
        other_repo: String,
        exe: String,
    }

    fn setup() -> Setup {
        let tmp = tempfile::tempdir().expect("tmp");
        let home = Home::at(tmp.path().join("home"));
        home.upsert(&record(ID)).expect("save");
        home.upsert(&record(OTHER_ID)).expect("save");
        let mkdir = |name: &str| {
            let dir = tmp.path().join(name);
            std::fs::create_dir_all(&dir).expect("mkdir");
            store::canonical_dir(&dir).expect("canonical")
        };
        let (repo, other_repo) = (mkdir("repo"), mkdir("other"));
        let exe = tmp.path().join("bin").join("rag-mcp.exe");
        std::fs::create_dir_all(exe.parent().expect("parent")).expect("bin");
        std::fs::write(&exe, b"exe").expect("exe");
        Setup {
            exe: exe.to_string_lossy().into_owned(),
            home,
            repo,
            other_repo,
            _tmp: tmp,
        }
    }

    fn target<'a>(s: &'a Setup, binding: &'a BindingRecord, dir: &'a str) -> Target<'a> {
        Target {
            binding,
            dir,
            name: DEFAULT_NAME,
            exe: &s.exe,
        }
    }

    fn roots(home: &Home, id: &str) -> Vec<String> {
        home.load()
            .expect("load")
            .into_iter()
            .find(|b| b.binding_id == id)
            .expect("b")
            .roots
    }

    #[test]
    fn the_preview_changes_nothing_and_shows_scope_exe_and_binding() {
        let s = setup();
        let binding = record(ID);
        let shown = preview(
            &target(&s, &binding, &s.repo),
            Some(Path::new(r"C:\Tools\claude.exe")),
        );
        assert_eq!(shown["status"], "preview");
        assert_eq!(shown["scope"], "local");
        assert_eq!(shown["exe"], s.exe.as_str());
        assert_eq!(shown["binding_id"], ID);
        let command: Vec<String> = serde_json::from_value(shown["command"].clone()).expect("array");
        assert_eq!(command[0], r"C:\Tools\claude.exe");
        assert_eq!(&command[1..], add_args(DEFAULT_NAME, &s.exe, ID).as_slice());
        assert!(!command.iter().any(|a| a == "project" || a.contains("rgd_")));
        assert!(roots(&s.home, ID).is_empty(), "nothing approved");
    }

    #[test]
    fn connecting_twice_adds_once_and_touches_no_other_entry() {
        let s = setup();
        let claude = FakeClaude::default();
        // Entries that are not ours: another name here, our name elsewhere.
        claude.put(&s.repo, "github", "npx", &["-y", "gh-mcp"]);
        claude.put(
            &s.other_repo,
            DEFAULT_NAME,
            "C:/elsewhere/rag-mcp.exe",
            &["--binding", OTHER_ID],
        );
        let binding = record(ID);
        let first = apply(&s.home, &target(&s, &binding, &s.repo), &claude).expect("connect");
        assert_eq!(
            (first["status"].as_str(), first["verified"].as_bool()),
            (Some("connected"), Some(true))
        );
        let again = apply(&s.home, &target(&s, &binding, &s.repo), &claude).expect("again");
        assert_eq!(again["status"], "already_connected");
        assert_eq!(roots(&s.home, ID), vec![s.repo.clone()]);
        let adds: Vec<_> = claude
            .calls
            .borrow()
            .iter()
            .filter(|(a, _)| a[1] == "add")
            .cloned()
            .collect();
        assert_eq!(adds.len(), 1);
        assert_eq!(
            adds[0].0,
            add_args(DEFAULT_NAME, &s.exe, ID),
            "an argument array"
        );
        assert_eq!(adds[0].1, s.repo, "run in the folder");
        let entries = claude.entries.borrow();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[&(s.repo.to_lowercase(), "github".into())].0, "npx");
        assert_eq!(
            entries[&(s.other_repo.to_lowercase(), DEFAULT_NAME.into())].1,
            ["--binding", OTHER_ID]
        );
    }

    #[test]
    fn a_name_taken_by_another_server_is_never_overwritten() {
        let s = setup();
        let claude = FakeClaude::default();
        claude.put(&s.repo, DEFAULT_NAME, "node", &["server.js"]);
        let binding = record(ID);
        let refused = apply(&s.home, &target(&s, &binding, &s.repo), &claude).expect_err("taken");
        assert!(
            refused.message.contains("nothing was changed"),
            "{}",
            refused.message
        );
        assert!(roots(&s.home, ID).is_empty());
        assert_eq!(
            claude.entries.borrow()[&(s.repo.to_lowercase(), DEFAULT_NAME.into())].0,
            "node"
        );
        // Same exe, another binding: not ours either.
        claude.put(&s.repo, DEFAULT_NAME, &s.exe, &["--binding", OTHER_ID]);
        assert!(apply(&s.home, &target(&s, &binding, &s.repo), &claude).is_err());
        assert!(
            !claude
                .calls
                .borrow()
                .iter()
                .any(|(a, _)| a[1] == "add" || a[1] == "remove")
        );
    }

    #[test]
    fn only_a_cloud_channel_binding_is_connected_to_claude_code() {
        let s = setup();
        let claude = FakeClaude::default();
        let mut internal = record(ID);
        internal.channel = "internal".into();
        s.home.upsert(&internal).expect("save");
        let shown = preview(&target(&s, &internal, &s.repo), None);
        let warnings = shown["warnings"].as_array().expect("warnings");
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].as_str().expect("text").contains("claude_cloud"));
        for refused in [
            apply(&s.home, &target(&s, &internal, &s.repo), &claude),
            approve_only(&s.home, &target(&s, &internal, &s.repo)),
        ] {
            let message = refused.expect_err("internal channel").message;
            assert!(message.contains("nothing was changed"), "{message}");
        }
        assert!(roots(&s.home, ID).is_empty());
        assert!(
            claude.calls.borrow().is_empty(),
            "refused before running the CLI"
        );
        let cloud = record(ID);
        assert_eq!(
            preview(&target(&s, &cloud, &s.repo), None)["warnings"],
            json!([])
        );
    }

    #[test]
    fn one_route_per_project_and_folder() {
        let s = setup();
        let claude = FakeClaude::default();
        // The other binding of the same project already reaches `repo`.
        approve_root(&s.home, OTHER_ID, &s.repo).expect("root");
        let sub = Path::new(&s.repo).join("sub");
        std::fs::create_dir_all(&sub).expect("sub");
        let sub = store::canonical_dir(&sub).expect("canonical");
        let binding = record(ID);
        for dir in [&s.repo, &sub] {
            let refused =
                apply(&s.home, &target(&s, &binding, dir), &claude).expect_err("second route");
            assert!(
                refused.message.contains("one route per project"),
                "{}",
                refused.message
            );
            assert!(approve_only(&s.home, &target(&s, &binding, dir)).is_err());
        }
        assert!(roots(&s.home, ID).is_empty());
        assert!(
            claude.calls.borrow().is_empty(),
            "refused before running the CLI"
        );
        // Another project's binding on the same folder is not a second route.
        let mut other_project = record(OTHER_ID);
        other_project.project_id = "P2".into();
        s.home.upsert(&other_project).expect("save");
        approve_root(&s.home, OTHER_ID, &s.repo).expect("root");
        apply(&s.home, &target(&s, &binding, &s.repo), &claude).expect("other project");
        apply(&s.home, &target(&s, &binding, &s.other_repo), &claude).expect("other folder");
    }

    #[test]
    fn a_failed_add_takes_the_folder_back() {
        let s = setup();
        let claude = FakeClaude {
            fail_add: true,
            ..FakeClaude::default()
        };
        let binding = record(ID);
        let failed =
            apply(&s.home, &target(&s, &binding, &s.repo), &claude).expect_err("add fails");
        assert!(
            failed.message.contains("mcp add failed"),
            "{}",
            failed.message
        );
        assert!(roots(&s.home, ID).is_empty());
        let missing = Target {
            exe: "C:/nope/rag-mcp.exe",
            ..target(&s, &binding, &s.repo)
        };
        assert!(apply(&s.home, &missing, &FakeClaude::default()).is_err());
    }

    #[test]
    fn disconnect_removes_only_our_entry_and_revokes_with_the_last_folder() {
        let s = setup();
        let claude = FakeClaude::default();
        let binding = record(ID);
        apply(&s.home, &target(&s, &binding, &s.repo), &claude).expect("repo");
        apply(&s.home, &target(&s, &binding, &s.other_repo), &claude).expect("other");
        claude.put(&s.repo, "github", "npx", &["gh"]);
        let mut revocations = 0;
        let mut revoke = |r: &BindingRecord| {
            assert_eq!(r.binding_id, ID);
            revocations += 1;
            Ok(Revoked::Now)
        };
        fn request<'a>(s: &'a Setup, dir: &'a str) -> Disconnect<'a> {
            Disconnect {
                binding_id: ID,
                dir,
                name: DEFAULT_NAME,
                exe: &s.exe,
                keep_binding: false,
            }
        }
        // One folder of two: entry removed, binding kept for the other one.
        let first =
            disconnect(&s.home, &request(&s, &s.repo), Some(&claude), &mut revoke).expect("first");
        assert_eq!(first["entry"]["result"], "removed");
        assert_eq!(
            (first["binding"].as_str(), first["folders_left"].as_u64()),
            (Some("kept"), Some(1))
        );
        assert_eq!(roots(&s.home, ID), vec![s.other_repo.clone()]);
        assert!(
            claude
                .entries
                .borrow()
                .contains_key(&(s.repo.to_lowercase(), "github".into()))
        );
        // The last folder: revoked at the Hub and forgotten here.
        let last = disconnect(
            &s.home,
            &request(&s, &s.other_repo),
            Some(&claude),
            &mut revoke,
        )
        .expect("last");
        assert_eq!(
            (last["hub"].as_str(), last["binding"].as_str()),
            (Some("revoked"), Some("forgotten"))
        );
        assert_eq!(revocations, 1);
        assert!(
            !s.home
                .load()
                .expect("load")
                .iter()
                .any(|b| b.binding_id == ID)
        );
        assert!(
            s.home
                .load()
                .expect("load")
                .iter()
                .any(|b| b.binding_id == OTHER_ID)
        );
        assert_eq!(claude.entries.borrow().len(), 1, "only github is left");
    }

    #[test]
    fn disconnect_leaves_an_entry_it_did_not_make_and_keeps_the_binding_if_the_hub_is_away() {
        let s = setup();
        let claude = FakeClaude::default();
        claude.put(&s.repo, DEFAULT_NAME, "node", &["server.js"]);
        approve_root(&s.home, ID, &s.repo).expect("root");
        let request = Disconnect {
            binding_id: ID,
            dir: &s.repo,
            name: DEFAULT_NAME,
            exe: &s.exe,
            keep_binding: false,
        };
        let mut away = |_: &BindingRecord| {
            Err(Failure {
                exit: EXIT_NETWORK,
                code: Some("hub_unreachable".into()),
                message: "cannot connect".into(),
            })
        };
        let failed = disconnect(&s.home, &request, Some(&claude), &mut away).expect_err("hub away");
        assert_eq!(failed.exit, EXIT_NETWORK);
        assert!(
            failed
                .message
                .contains("revoke it on the AI connections page")
        );
        assert_eq!(
            claude.entries.borrow()[&(s.repo.to_lowercase(), DEFAULT_NAME.into())].0,
            "node"
        );
        assert!(
            s.home
                .load()
                .expect("load")
                .iter()
                .any(|b| b.binding_id == ID),
            "kept to retry"
        );
        assert!(!claude.calls.borrow().iter().any(|(a, _)| a[1] == "remove"));
        // Without the CLI: the command to run is shown; an already revoked
        // credential counts as done.
        let mut already = |_: &BindingRecord| Ok(Revoked::Already("credential_revoked".into()));
        let done = disconnect(&s.home, &request, None, &mut already).expect("manual");
        assert_eq!(done["entry"]["result"], "manual");
        assert_eq!(done["binding"], "forgotten");
    }

    #[test]
    fn revocation_outcomes_are_read_from_the_bridge_failure() {
        let pair_again = |code: &str| Failure {
            exit: EXIT_PAIR_AGAIN,
            code: Some(code.into()),
            message: String::new(),
        };
        assert_eq!(revoked_from(Ok(json!({}))), Ok(Revoked::Now));
        for code in [
            "credential_revoked",
            "credential_expired",
            "invalid_credential",
        ] {
            assert_eq!(
                revoked_from(Err(pair_again(code))),
                Ok(Revoked::Already(code.into()))
            );
        }
        let no_secret = Failure {
            exit: EXIT_PAIR_AGAIN,
            code: None,
            message: "no stored credential".into(),
        };
        assert!(
            revoked_from(Err(no_secret)).is_err(),
            "cannot tell: report it"
        );
        let away = Failure {
            exit: EXIT_NETWORK,
            code: Some("hub_unreachable".into()),
            message: String::new(),
        };
        assert!(revoked_from(Err(away)).is_err());
    }

    #[test]
    fn the_cli_is_found_on_path_else_in_the_newest_extension() {
        let tmp = tempfile::tempdir().expect("tmp");
        let ext = |version: &str| {
            let dir = tmp
                .path()
                .join("profile")
                .join(".vscode")
                .join("extensions")
                .join(format!("{EXTENSION_PREFIX}{version}-win32-x64"))
                .join("resources")
                .join("native-binary");
            std::fs::create_dir_all(&dir).expect("mkdir");
            std::fs::write(dir.join("claude.exe"), b"x").expect("exe");
            dir.join("claude.exe")
        };
        let (_old, new) = (ext("2.1.9"), ext("2.1.353"));
        std::fs::create_dir_all(
            tmp.path()
                .join("profile")
                .join(".vscode")
                .join("extensions")
                .join("other.ext-9.9.9"),
        )
        .expect("other");
        let profile = Some(tmp.path().join("profile"));
        let empty_path = Some(OsString::from(tmp.path().join("nothing")));
        assert_eq!(
            find_claude(None, empty_path.clone(), profile.clone()),
            Ok(Some(new)),
            "extension only"
        );
        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&bin).expect("bin");
        std::fs::write(bin.join("claude.cmd"), b"@echo").expect("cmd");
        assert_eq!(
            find_claude(None, Some(OsString::from(&bin)), profile.clone()),
            Ok(Some(bin.join("claude.cmd"))),
            "PATH first"
        );
        assert_eq!(find_claude(None, empty_path.clone(), None), Ok(None));
        assert!(find_claude(Some(&tmp.path().join("missing.exe")), None, None).is_err());
    }

    #[test]
    fn entries_are_recognised_by_exe_and_binding_only() {
        let ran = |code, stdout: &str| Ran {
            code: Some(code),
            stdout: stdout.into(),
            stderr: String::new(),
        };
        let text = |command: &str, args: &str| {
            format!("x:\n  Type: stdio\n  Command: {command}\n  Args: {args}\n")
        };
        let exe = r"C:\Program Files\RAG\rag-mcp.exe";
        assert_eq!(
            classify(&ran(0, &text(exe, &format!("--binding {ID}"))), exe, ID),
            Entry::Ours
        );
        assert_eq!(
            classify(
                &ran(
                    0,
                    &text(
                        &format!("\"{}\"", exe.to_uppercase()),
                        &format!("--binding {ID}")
                    )
                ),
                exe,
                ID
            ),
            Entry::Ours
        );
        assert!(matches!(
            classify(
                &ran(0, &text(exe, &format!("--binding {OTHER_ID}"))),
                exe,
                ID
            ),
            Entry::Other(_)
        ));
        assert!(matches!(
            classify(
                &ran(0, &text(exe, &format!("--binding {ID} --hub x"))),
                exe,
                ID
            ),
            Entry::Other(_)
        ));
        assert!(matches!(
            classify(&ran(0, &text("node", "x.js")), exe, ID),
            Entry::Other(_)
        ));
        assert!(matches!(
            classify(&ran(0, "unknown format"), exe, ID),
            Entry::Other(_)
        ));
        assert_eq!(
            classify(&ran(1, "No MCP server found"), exe, ID),
            Entry::Absent
        );
        assert!(
            valid_name(DEFAULT_NAME)
                && !valid_name("a b")
                && !valid_name("")
                && !valid_name("x;rm")
        );
        assert_eq!(
            shown(r"C:\Tools\claude.exe", &add_args("rag-studio", exe, ID)),
            format!(
                r"C:\Tools\claude.exe mcp add --scope local --transport stdio rag-studio -- 'C:\Program Files\RAG\rag-mcp.exe' --binding {ID}"
            )
        );
    }
}
