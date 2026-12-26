//! `rag-bridge` commands. Results go to stdout as JSON; prompts and errors
//! go to stderr. No secret is ever taken from the command line or printed:
//! the pairing code comes from stdin, tokens stay in the DPAPI store.

use std::ffi::OsString;
use std::io::{BufRead, Read, Write};
use std::path::PathBuf;
use std::time::Duration;

use clap::{Args, Parser, Subcommand};
use serde_json::{Value, json};

use crate::connect::{self, ClaudeCli, ClaudeExe, Disconnect, Target};
use crate::hub::{
    self, EXIT_OK, EXIT_PAIR_AGAIN, EXIT_USAGE, Failure, PairProgress, PairRequest, Session, encode,
};
use crate::store::{BindingRecord, Home, Purpose, valid_binding_id};

/// Longest query read from stdin.
const MAX_QUERY_BYTES: usize = 4096;

#[derive(Parser, Debug)]
#[command(
    name = "rag-bridge",
    version,
    about = "Read-only device bridge for RAG Studio: pair this device with a Hub project, then read status, search results and chunks with its own credential."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Pair this device. The one-time code is read from stdin.
    Pair(PairArgs),
    /// List the bindings stored on this device (no secret).
    List,
    /// Index status of the bound project.
    Status(Pick),
    /// Search the bound project. The query is read from stdin unless given.
    Search(SearchArgs),
    /// Read one window of a chunk returned by a search.
    Chunk(ChunkArgs),
    /// Renew the credential now.
    Renew(Pick),
    /// Forget a binding on this device (revoke it on the Hub's Web page).
    Forget(ForgetArgs),
    /// Show how a folder would be connected to Claude Code (local scope);
    /// with --apply, approve the folder and add the MCP server.
    Connect(ConnectArgs),
    /// Remove the MCP server this tool added for a folder, release the
    /// folder and, when no folder is left, revoke the binding at the Hub.
    Disconnect(DisconnectArgs),
}

#[derive(Args, Debug)]
struct Folder {
    /// The binding to connect.
    #[arg(long)]
    binding: String,
    /// The repository folder Claude Code is opened in (default: the
    /// working folder).
    #[arg(long)]
    dir: Option<PathBuf>,
    /// The MCP server name in Claude Code.
    #[arg(long, default_value = connect::DEFAULT_NAME)]
    name: String,
    /// The Claude Code CLI (default: `claude` on PATH, else the copy in the
    /// VS Code extension).
    #[arg(long)]
    claude: Option<PathBuf>,
    /// `rag-mcp.exe` (default: next to this program).
    #[arg(long = "mcp-exe")]
    mcp_exe: Option<PathBuf>,
}

#[derive(Args, Debug)]
struct ConnectArgs {
    #[command(flatten)]
    folder: Folder,
    /// Make the change (without it, only the preview is shown).
    #[arg(long)]
    apply: bool,
}

#[derive(Args, Debug)]
struct DisconnectArgs {
    #[command(flatten)]
    folder: Folder,
    /// Keep the binding even when no approved folder is left.
    #[arg(long = "keep-binding")]
    keep_binding: bool,
}

#[derive(Args, Debug)]
struct PairArgs {
    /// The Hub address shown on the pairing page, https://host[:port].
    #[arg(long)]
    hub: String,
    /// The project id shown on the pairing page.
    #[arg(long)]
    project: String,
    /// This device's name, shown to the person before they confirm.
    #[arg(long = "device-name")]
    device_name: String,
    /// PEM file of the CA that signed the Hub certificate (else the Windows
    /// ROOT store is used).
    #[arg(long = "ca-file")]
    ca_file: Option<String>,
    /// Connect to this IP address instead of resolving the Hub name.
    #[arg(long)]
    resolve: Option<String>,
    /// Seconds to wait for the confirmation.
    #[arg(long, default_value_t = hub::PAIR_WAIT.as_secs())]
    wait: u64,
}

#[derive(Args, Debug, Default)]
struct Pick {
    /// The binding to use.
    #[arg(long)]
    binding: Option<String>,
    /// The project whose binding to use.
    #[arg(long)]
    project: Option<String>,
}

#[derive(Args, Debug)]
struct SearchArgs {
    #[command(flatten)]
    pick: Pick,
    /// The query (read from stdin when absent).
    #[arg(long)]
    query: Option<String>,
    /// How many results.
    #[arg(long)]
    k: Option<u32>,
}

#[derive(Args, Debug)]
struct ChunkArgs {
    #[command(flatten)]
    pick: Pick,
    /// `snapshot_id` from the search result.
    #[arg(long)]
    snapshot: String,
    /// `chunk_id` from the search result.
    #[arg(long)]
    chunk: String,
    /// `next_cursor` or `previous_cursor` from an earlier window.
    #[arg(long)]
    cursor: Option<String>,
}

#[derive(Args, Debug)]
struct ForgetArgs {
    #[arg(long)]
    binding: String,
}

/// Where a command reads and writes; the binary passes the real handles.
pub struct Io<'a> {
    pub stdin: &'a mut dyn BufRead,
    pub stdin_is_terminal: bool,
    pub stdout: &'a mut dyn Write,
    pub stderr: &'a mut dyn Write,
}

/// Runs one command and returns the process exit code.
pub fn run(args: impl IntoIterator<Item = OsString>, home: Option<Home>, io: &mut Io<'_>) -> i32 {
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(error) => {
            let shown = error.render().to_string();
            return if error.use_stderr() {
                let _ = io.stderr.write_all(shown.as_bytes());
                EXIT_USAGE
            } else {
                let _ = io.stdout.write_all(shown.as_bytes());
                EXIT_OK
            };
        }
    };
    let home = match home.map_or_else(Home::locate, Ok) {
        Ok(home) => home,
        Err(message) => return report(io, &Failure::local(message)),
    };
    match execute(cli.command, &home, io) {
        Ok(value) => {
            let mut text = value.to_string();
            text.push('\n');
            let _ = io.stdout.write_all(text.as_bytes());
            EXIT_OK
        }
        Err(failure) => report(io, &failure),
    }
}

fn report(io: &mut Io<'_>, failure: &Failure) -> i32 {
    let code = failure
        .code
        .as_deref()
        .map(|code| format!(" [{code}]"))
        .unwrap_or_default();
    let _ = writeln!(io.stderr, "rag-bridge: {}{code}", failure.message);
    failure.exit
}

struct Stderr<'a, 'b>(&'a mut Io<'b>);

impl PairProgress for Stderr<'_, '_> {
    fn claimed(&mut self, device_label: &str, channel: &str) {
        let _ = writeln!(
            self.0.stderr,
            "Claimed as \"{device_label}\" ({channel}). Confirm this device on the Hub's AI connections page; waiting..."
        );
    }
}

fn read_line(io: &mut Io<'_>) -> Result<String, Failure> {
    let mut line = String::new();
    io.stdin
        .read_line(&mut line)
        .map_err(|error| Failure::usage(format!("cannot read stdin: {error}")))?;
    Ok(line.trim().to_owned())
}

fn execute(command: Command, home: &Home, io: &mut Io<'_>) -> Result<Value, Failure> {
    match command {
        Command::Pair(args) => pair(args, home, io),
        Command::List => {
            let bindings = home.load().map_err(Failure::local)?;
            Ok(json!({ "bindings": bindings }))
        }
        Command::Status(pick) => {
            let mut session = Session::open(home, select(home, &pick)?)?;
            let path = format!(
                "/api/v1/projects/{}/status",
                encode(&session.record().project_id)
            );
            session.read("GET", &path, None)
        }
        Command::Search(args) => {
            let query = match args.query {
                Some(query) => query,
                None => {
                    if io.stdin_is_terminal {
                        let _ = write!(io.stderr, "Query: ");
                        let _ = io.stderr.flush();
                    }
                    let mut text = String::new();
                    Read::take(&mut *io.stdin, MAX_QUERY_BYTES as u64 + 1)
                        .read_to_string(&mut text)
                        .map_err(|error| Failure::usage(format!("cannot read stdin: {error}")))?;
                    if text.len() > MAX_QUERY_BYTES {
                        return Err(Failure::usage("the query is too long"));
                    }
                    text
                }
            };
            let query = query.trim();
            if query.is_empty() {
                return Err(Failure::usage("give a query on stdin or with --query"));
            }
            let mut body = json!({ "query": query });
            if let Some(k) = args.k {
                body["k"] = json!(k);
            }
            let mut session = Session::open(home, select(home, &args.pick)?)?;
            let path = format!(
                "/api/v1/projects/{}/search",
                encode(&session.record().project_id)
            );
            session.read("POST", &path, Some(body.to_string().as_bytes()))
        }
        Command::Chunk(args) => {
            let mut session = Session::open(home, select(home, &args.pick)?)?;
            let mut path = format!(
                "/api/v1/projects/{}/snapshots/{}/chunks/{}",
                encode(&session.record().project_id),
                encode(&args.snapshot),
                encode(&args.chunk)
            );
            if let Some(cursor) = &args.cursor {
                path.push_str("?cursor=");
                path.push_str(&encode(cursor));
            }
            session.read("GET", &path, None)
        }
        Command::Renew(pick) => {
            let mut session = Session::open(home, select(home, &pick)?)?;
            session.renew()?;
            let record = session.record();
            Ok(json!({
                "status": "renewed",
                "binding_id": record.binding_id,
                "access_expires_at": record.access_expires_at,
                "refresh_expires_at": record.refresh_expires_at,
            }))
        }
        Command::Forget(args) => {
            if !valid_binding_id(&args.binding) {
                return Err(Failure::usage("--binding must be a binding id"));
            }
            let removed = home.remove(&args.binding).map_err(Failure::local)?;
            if !removed {
                return Err(Failure::local("no such binding on this device"));
            }
            Ok(json!({
                "status": "forgotten",
                "binding_id": args.binding,
                "note": "the binding still exists on the Hub until it is revoked on the AI connections page",
            }))
        }
        Command::Connect(args) => connect_folder(args, home),
        Command::Disconnect(args) => disconnect_folder(args, home),
    }
}

/// The checked parts of `--binding`, `--dir`, `--name`, `--mcp-exe`.
struct Resolved {
    dir: String,
    exe: String,
    claude: Option<PathBuf>,
}

fn resolve(folder: &Folder) -> Result<Resolved, Failure> {
    if !valid_binding_id(&folder.binding) {
        return Err(Failure::usage("--binding must be a binding id"));
    }
    if !connect::valid_name(&folder.name) {
        return Err(Failure::usage(
            "--name may use letters, digits, '-' and '_' only (at most 64)",
        ));
    }
    let claude = connect::find_claude(
        folder.claude.as_deref(),
        std::env::var_os("PATH"),
        std::env::var_os("USERPROFILE").map(PathBuf::from),
    )
    .map_err(Failure::usage)?;
    Ok(Resolved {
        dir: connect::folder(folder.dir.as_deref())?,
        exe: connect::mcp_exe(folder.mcp_exe.as_deref())?,
        claude,
    })
}

fn connect_folder(args: ConnectArgs, home: &Home) -> Result<Value, Failure> {
    let found = resolve(&args.folder)?;
    let binding = home
        .load()
        .map_err(Failure::local)?
        .into_iter()
        .find(|b| b.binding_id == args.folder.binding)
        .ok_or_else(|| {
            Failure::pair_again(None, "no such binding on this device: run rag-bridge pair")
        })?;
    let target = Target {
        binding: &binding,
        dir: &found.dir,
        name: &args.folder.name,
        exe: &found.exe,
    };
    match (args.apply, found.claude) {
        (false, claude) => Ok(connect::preview(&target, claude.as_deref())),
        (true, None) => connect::approve_only(home, &target),
        (true, Some(path)) => connect::apply(home, &target, &ClaudeExe::new(path)),
    }
}

fn disconnect_folder(args: DisconnectArgs, home: &Home) -> Result<Value, Failure> {
    let found = resolve(&args.folder)?;
    let claude = found.claude.map(ClaudeExe::new);
    let request = Disconnect {
        binding_id: &args.folder.binding,
        dir: &found.dir,
        name: &args.folder.name,
        exe: &found.exe,
        keep_binding: args.keep_binding,
    };
    let mut revoke = |record: &BindingRecord| {
        let mut session = Session::open(home, record.clone())?;
        connect::revoked_from(session.revoke())
    };
    connect::disconnect(
        home,
        &request,
        claude.as_ref().map(|cli| cli as &dyn ClaudeCli),
        &mut revoke,
    )
}

fn pair(args: PairArgs, home: &Home, io: &mut Io<'_>) -> Result<Value, Failure> {
    if io.stdin_is_terminal {
        let _ = write!(io.stderr, "Pairing code shown on the Hub page: ");
        let _ = io.stderr.flush();
    }
    let code = zeroize::Zeroizing::new(read_line(io)?);
    if code.is_empty() {
        return Err(Failure::usage("type the pairing code on stdin"));
    }
    let request = PairRequest {
        purpose: Purpose::Read,
        hub: &args.hub,
        project_id: args.project.trim(),
        device_name: &args.device_name,
        ca_file: args.ca_file.as_deref(),
        resolve: args.resolve.as_deref(),
        code: &code,
        channel: None,
    };
    let record = hub::pair(
        home,
        &request,
        &mut Stderr(io),
        Duration::from_secs(args.wait),
    )?;
    Ok(json!({
        "status": "paired",
        "binding_id": record.binding_id,
        "hub": record.hub,
        "project_id": record.project_id,
        "project_name": record.project_name,
        "channel": record.channel,
        "device_label": record.device_label,
        "access_expires_at": record.access_expires_at,
        "refresh_expires_at": record.refresh_expires_at,
    }))
}

/// The binding a read uses: `--binding`, else the only one (of `--project`).
fn select(home: &Home, pick: &Pick) -> Result<BindingRecord, Failure> {
    let all = home.load().map_err(Failure::local)?;
    let matching: Vec<BindingRecord> = all
        .into_iter()
        .filter(|b| pick.binding.as_ref().is_none_or(|id| &b.binding_id == id))
        .filter(|b| pick.project.as_ref().is_none_or(|id| &b.project_id == id))
        .collect();
    match matching.len() {
        1 => Ok(matching.into_iter().next().expect("one")),
        0 => Err(Failure {
            exit: EXIT_PAIR_AGAIN,
            code: None,
            message: "no matching binding on this device: run rag-bridge pair".into(),
        }),
        _ => Err(Failure::usage(
            "several bindings match: give --binding (see rag-bridge list)",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_with(args: &[&str], stdin: &str, home: &Home) -> (i32, String, String) {
        let mut input = std::io::Cursor::new(stdin.as_bytes().to_vec());
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(
            args.iter().map(OsString::from),
            Some(Home::at(home.dir().to_path_buf())),
            &mut Io {
                stdin: &mut input,
                stdin_is_terminal: false,
                stdout: &mut out,
                stderr: &mut err,
            },
        );
        (
            code,
            String::from_utf8(out).expect("utf8"),
            String::from_utf8(err).expect("utf8"),
        )
    }

    #[test]
    fn secrets_are_not_accepted_as_arguments() {
        let dir = tempfile::tempdir().expect("tmp");
        let home = Home::at(dir.path().to_path_buf());
        let base = [
            "rag-bridge",
            "pair",
            "--hub",
            "http://127.0.0.1:9",
            "--project",
            "p",
            "--device-name",
            "B",
        ];
        for extra in [
            ["--code", "ABCDE-12345"],
            ["--token", "rgd_a_x"],
            ["--access-token", "rgd_a_x"],
            ["--refresh-token", "rgd_r_x"],
        ] {
            let args: Vec<&str> = base.iter().copied().chain(extra).collect();
            let (code, out, err) = run_with(&args, "", &home);
            assert_eq!(code, EXIT_USAGE, "{extra:?}");
            assert!(out.is_empty());
            assert!(err.contains("unexpected argument"), "{err}");
        }
        let (code, _, err) = run_with(&base, "\n", &home);
        assert_eq!(code, EXIT_USAGE, "{err}");
        assert!(err.contains("pairing code"), "{err}");
    }

    #[test]
    fn reads_need_a_binding_and_help_goes_to_stdout() {
        let dir = tempfile::tempdir().expect("tmp");
        let home = Home::at(dir.path().to_path_buf());
        let (code, out, _) = run_with(&["rag-bridge", "list"], "", &home);
        assert_eq!((code, out.trim()), (EXIT_OK, "{\"bindings\":[]}"));
        let (code, _, err) = run_with(&["rag-bridge", "status"], "", &home);
        assert_eq!(code, EXIT_PAIR_AGAIN, "{err}");
        let (code, _, err) = run_with(&["rag-bridge", "search", "--query", " "], "", &home);
        assert_eq!(code, EXIT_USAGE, "{err}");
        let (code, _, _) = run_with(&["rag-bridge", "forget", "--binding", "../x"], "", &home);
        assert_eq!(code, EXIT_USAGE);
        let (code, out, _) = run_with(&["rag-bridge", "--help"], "", &home);
        assert_eq!(code, EXIT_OK);
        assert!(out.contains("pair") && out.contains("search"));
        let (code, _, _) = run_with(&["rag-bridge"], "", &home);
        assert_eq!(code, EXIT_USAGE);
    }
}
