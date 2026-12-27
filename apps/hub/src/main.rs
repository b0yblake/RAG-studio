mod recovery;

use std::process::ExitCode;

use std::io::Read;
use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use rag_core::data_root::DataRoot;
use rag_hub::admin::AdminError;
use rag_hub::config::{DataRootArg, HubArgs};
use rag_hub::runtime::exit_code;
use rag_hub::{Hub, HubConfig, logging};

#[derive(Debug, Parser)]
#[command(name = "rag-hub", version, about = "RAG Studio Hub")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run in the foreground (development and tests). Ctrl+C stops cleanly.
    Run(HubArgs),
    /// Entry point for the Windows Service Control Manager. Not for manual use.
    Service {
        #[command(flatten)]
        hub: HubArgs,
        /// Name the service was installed under.
        #[arg(long, default_value = "RAGStudioHub")]
        service_name: String,
    },
    /// Local administration while the Hub is stopped.
    Admin {
        #[command(subcommand)]
        command: AdminCommand,
    },
    /// Encrypted backups of the library, made while the Hub works.
    Backup {
        #[command(subcommand)]
        command: recovery::BackupCommand,
    },
    /// Bring a backup back (the Hub must be stopped).
    Restore {
        #[command(subcommand)]
        command: recovery::RestoreCommand,
    },
    /// Embedding models (local files only; the Hub must be stopped).
    Model {
        #[command(subcommand)]
        command: ModelCommand,
    },
    /// Rerankers, which order the results of a hybrid search (local files
    /// only; the Hub must be stopped).
    Reranker {
        #[command(subcommand)]
        command: ModelCommand,
    },
}

#[derive(Debug, Subcommand)]
enum ModelCommand {
    /// Check a model brought as local files (every SHA-256, the ONNX
    /// Runtime, the session and a probe). Writes nothing unless --apply.
    Import {
        #[command(flatten)]
        data_root: DataRootArg,
        /// Folder with the ONNX model and the tokenizer files.
        #[arg(long)]
        model_dir: PathBuf,
        /// Folder with onnxruntime.dll.
        #[arg(long)]
        runtime_dir: PathBuf,
        /// Manifest. Default: rag-model.json (rag-reranker.json for a
        /// reranker) in the model folder.
        #[arg(long)]
        manifest: Option<PathBuf>,
        /// Runtime manifest. Default: <runtime-dir>/rag-runtime.json.
        #[arg(long)]
        runtime_manifest: Option<PathBuf>,
        /// Copy the files under the data root and record the model as
        /// verified (not yet used).
        #[arg(long)]
        apply: bool,
    },
    /// Make an imported model the active one (loaded and checked first).
    Publish {
        #[command(flatten)]
        data_root: DataRootArg,
        /// Its id, as `list` shows it.
        id: String,
    },
    /// Take a model out of use. Without an embedding model searches use
    /// keywords; without a reranker they keep the order of the two branches.
    Retire {
        #[command(flatten)]
        data_root: DataRootArg,
        id: String,
    },
    /// List imported models.
    List {
        #[command(flatten)]
        data_root: DataRootArg,
    },
}

#[derive(Debug, Subcommand)]
enum AdminCommand {
    /// Create a Hub operator (the first one, or a recovery account). Asks
    /// for the password without echo; nothing is created with a default.
    CreateOperator {
        #[command(flatten)]
        data_root: DataRootArg,
        /// Login: 3–64 characters of a-z, 0-9, '.', '_', '-'.
        #[arg(long)]
        login: String,
        /// Display name. Default: the login.
        #[arg(long)]
        display_name: Option<String>,
        /// Read the password from the first line of standard input (scripts).
        #[arg(long)]
        password_stdin: bool,
    },
    /// Give an account a new password and end its sessions. Does not enable
    /// a disabled account.
    SetPassword {
        #[command(flatten)]
        data_root: DataRootArg,
        #[arg(long)]
        login: String,
        /// Read the password from the first line of standard input (scripts).
        #[arg(long)]
        password_stdin: bool,
    },
}

fn code(value: i32) -> ExitCode {
    ExitCode::from(u8::try_from(value).unwrap_or(1))
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            let _ = error.print();
            return if error.use_stderr() {
                code(exit_code::USAGE)
            } else {
                code(exit_code::OK)
            };
        }
    };
    match cli.command {
        Command::Run(args) => run_console(&args),
        Command::Service { hub, service_name } => run_service(&hub, service_name),
        Command::Admin {
            command:
                AdminCommand::CreateOperator {
                    data_root,
                    login,
                    display_name,
                    password_stdin,
                },
        } => admin(&data_root, password_stdin, |root, password| {
            let name = display_name.as_deref().unwrap_or(&login);
            let user = rag_hub::admin::create_operator(root, &login, name, password)?;
            println!("created operator {} ({})", user.login, user.id);
            Ok(())
        }),
        Command::Admin {
            command:
                AdminCommand::SetPassword {
                    data_root,
                    login,
                    password_stdin,
                },
        } => admin(&data_root, password_stdin, |root, password| {
            rag_hub::admin::set_password(root, &login, password)?;
            println!("password set for {login}");
            Ok(())
        }),
        Command::Backup { command } => recovered(recovery::backup(command)),
        Command::Restore { command } => recovered(recovery::restore(command)),
        Command::Model { command } => with_data_root(command, model),
        Command::Reranker { command } => with_data_root(command, reranker),
    }
}

/// Resolves the data root of `command`, runs it and turns the outcome into
/// the exit code.
fn with_data_root(
    command: ModelCommand,
    run: impl FnOnce(&DataRoot, ModelCommand) -> Result<(), CommandError>,
) -> ExitCode {
    let data_root = match &command {
        ModelCommand::Import { data_root, .. }
        | ModelCommand::Publish { data_root, .. }
        | ModelCommand::Retire { data_root, .. }
        | ModelCommand::List { data_root } => data_root,
    };
    let root = match data_root.resolve() {
        Ok(root) => root,
        Err(error) => {
            eprintln!("rag-hub: {error}");
            return code(exit_code::INVALID_CONFIG);
        }
    };
    match run(&root, command) {
        Ok(()) => code(exit_code::OK),
        Err(CommandError::Manifest(error)) => {
            eprintln!("rag-hub: {error}");
            code(exit_code::USAGE)
        }
        Err(CommandError::Admin(error)) => {
            eprintln!("rag-hub: {error}");
            code(error.exit_code())
        }
    }
}

enum CommandError {
    /// A manifest cannot be read or is not valid.
    Manifest(String),
    Admin(AdminError),
}

impl From<String> for CommandError {
    fn from(error: String) -> Self {
        Self::Manifest(error)
    }
}

impl From<AdminError> for CommandError {
    fn from(error: AdminError) -> Self {
        Self::Admin(error)
    }
}

fn read_manifest<T>(
    path: &Path,
    parse: impl FnOnce(&str) -> Result<T, rag_models::ModelError>,
) -> Result<T, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    parse(&text).map_err(|error| format!("{}: {error} ({})", path.display(), error.code()))
}

fn print_row(row: &rag_models::registry::ModelRow) {
    println!(
        "{}  {:<8}  {}  {} dims  runtime {}  imported {}",
        row.id, row.state, row.name, row.dimensions, row.runtime.version, row.imported_at
    );
}

fn read_runtime(
    runtime_dir: &Path,
    manifest: Option<PathBuf>,
) -> Result<rag_models::RuntimeManifest, String> {
    let path = manifest.unwrap_or_else(|| runtime_dir.join("rag-runtime.json"));
    read_manifest(&path, rag_models::RuntimeManifest::parse)
}

fn model(root: &DataRoot, command: ModelCommand) -> Result<(), CommandError> {
    match command {
        ModelCommand::Import {
            model_dir,
            runtime_dir,
            manifest,
            runtime_manifest,
            apply,
            ..
        } => {
            let manifest = manifest.unwrap_or_else(|| model_dir.join("rag-model.json"));
            let source = rag_models::registry::Source {
                model: read_manifest(&manifest, rag_models::ModelManifest::parse)?,
                runtime: read_runtime(&runtime_dir, runtime_manifest)?,
                model_dir,
                runtime_dir,
            };
            let report = rag_hub::admin::model_import(root, &source, apply)?;
            let p = &report.preview;
            println!("model {} ({})", p.id, p.model.name);
            println!("  fingerprint {}", p.fingerprint);
            println!(
                "  files verified: {} model, {} runtime (ONNX Runtime {})",
                p.model.files.len(),
                p.runtime.files.len(),
                p.runtime.version
            );
            println!(
                "  probe: {} dims, related {:.4} > unrelated {:.4}",
                p.probe.dimensions, p.probe.related, p.probe.unrelated
            );
            match report.recorded {
                Some(row) => println!(
                    "imported as {}; publish with `rag-hub model publish {}`",
                    row.state, row.id
                ),
                None => println!("{PREVIEW_ONLY}"),
            }
        }
        ModelCommand::Publish { id, .. } => {
            let row = rag_hub::admin::model_publish(root, &id)?;
            println!("published");
            print_row(&row);
        }
        ModelCommand::Retire { id, .. } => {
            let row = rag_hub::admin::model_retire(root, &id)?;
            println!("retired");
            print_row(&row);
        }
        ModelCommand::List { .. } => {
            let rows = rag_hub::admin::model_list(root)?;
            if rows.is_empty() {
                println!("no models imported");
            }
            rows.iter().for_each(print_row);
        }
    }
    Ok(())
}

const PREVIEW_ONLY: &str = "preview only: nothing written (add --apply to import)";

fn print_reranker(row: &rag_models::rerank_registry::RerankRow) {
    println!(
        "{}  {:<8}  {}  thresholds {} / {}  runtime {}  imported {}",
        row.id,
        row.state,
        row.name,
        row.model.min_best,
        row.model.min_each,
        row.runtime.version,
        row.imported_at
    );
}

fn reranker(root: &DataRoot, command: ModelCommand) -> Result<(), CommandError> {
    match command {
        ModelCommand::Import {
            model_dir,
            runtime_dir,
            manifest,
            runtime_manifest,
            apply,
            ..
        } => {
            let manifest = manifest.unwrap_or_else(|| model_dir.join("rag-reranker.json"));
            let source = rag_models::rerank_registry::RerankSource {
                model: read_manifest(&manifest, rag_models::RerankManifest::parse)?,
                runtime: read_runtime(&runtime_dir, runtime_manifest)?,
                model_dir,
                runtime_dir,
            };
            let report = rag_hub::admin::reranker_import(root, &source, apply)?;
            let p = &report.preview;
            println!("reranker {} ({})", p.id, p.model.name);
            println!("  fingerprint {}", p.fingerprint);
            println!(
                "  files verified: {} model, {} runtime (ONNX Runtime {})",
                p.model.files.len(),
                p.runtime.files.len(),
                p.runtime.version
            );
            println!(
                "  probe: {} published scores, at most {:.3} away (allowed {})",
                p.probe.pairs, p.probe.worst_difference, p.model.reference_tolerance
            );
            println!(
                "  thresholds: best {}, each {}",
                p.model.min_best, p.model.min_each
            );
            let budget = rag_hub::rerank::BUDGET.as_millis();
            println!(
                "  slowest question here: {} ms of the {budget} ms a search allows",
                report.slowest_ms
            );
            if u128::from(report.slowest_ms) > budget {
                println!(
                    "  WARNING: too slow on this machine; questions with long passages will keep the order of the two branches"
                );
            }
            match report.recorded {
                Some(row) => println!(
                    "imported as {}; publish with `rag-hub reranker publish {}`",
                    row.state, row.id
                ),
                None => println!("{PREVIEW_ONLY}"),
            }
        }
        ModelCommand::Publish { id, .. } => {
            let row = rag_hub::admin::reranker_publish(root, &id)?;
            println!("published");
            print_reranker(&row);
        }
        ModelCommand::Retire { id, .. } => {
            let row = rag_hub::admin::reranker_retire(root, &id)?;
            println!("retired");
            print_reranker(&row);
        }
        ModelCommand::List { .. } => {
            let rows = rag_hub::admin::reranker_list(root)?;
            if rows.is_empty() {
                println!("no rerankers imported");
            }
            rows.iter().for_each(print_reranker);
        }
    }
    Ok(())
}

fn read_password(from_stdin: bool) -> Result<String, String> {
    if from_stdin {
        let mut input = String::new();
        std::io::stdin()
            .take(4096)
            .read_to_string(&mut input)
            .map_err(|error| format!("cannot read standard input: {error}"))?;
        let line = input.lines().next().unwrap_or_default().to_owned();
        return Ok(line);
    }
    let first = rpassword::prompt_password("Password: ")
        .map_err(|error| format!("cannot read password: {error}"))?;
    let second = rpassword::prompt_password("Repeat password: ")
        .map_err(|error| format!("cannot read password: {error}"))?;
    if first != second {
        return Err("passwords do not match".to_owned());
    }
    Ok(first)
}

fn recovered(done: Result<(), recovery::RecoveryError>) -> ExitCode {
    match done {
        Ok(()) => code(exit_code::OK),
        Err(error) => {
            eprintln!("rag-hub: {error}");
            code(error.exit_code())
        }
    }
}

/// Runs an admin command that takes a password.
fn admin(
    data_root: &DataRootArg,
    password_stdin: bool,
    run: impl FnOnce(&DataRoot, &str) -> Result<(), AdminError>,
) -> ExitCode {
    let root = match data_root.resolve() {
        Ok(root) => root,
        Err(error) => {
            eprintln!("rag-hub: {error}");
            return code(exit_code::INVALID_CONFIG);
        }
    };
    let password = match read_password(password_stdin) {
        Ok(password) => password,
        Err(error) => {
            eprintln!("rag-hub: {error}");
            return code(exit_code::USAGE);
        }
    };
    match run(&root, &password) {
        Ok(()) => code(exit_code::OK),
        Err(error) => {
            eprintln!("rag-hub: {error}");
            code(error.exit_code())
        }
    }
}

fn resolve(args: &HubArgs) -> Result<HubConfig, ExitCode> {
    args.resolve().map_err(|error| {
        tracing::error!(%error, "invalid configuration");
        eprintln!("rag-hub: {error}");
        code(exit_code::INVALID_CONFIG)
    })
}

fn run_console(args: &HubArgs) -> ExitCode {
    let _log = logging::init_console();
    let config = match resolve(args) {
        Ok(config) => config,
        Err(exit) => return exit,
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("rag-hub: cannot start runtime: {error}");
            return code(exit_code::FAILURE);
        }
    };
    let outcome = runtime.block_on(async {
        let hub = Hub::start(config).await?;
        tracing::info!(addr = %hub.local_addr(), version = env!("CARGO_PKG_VERSION"), "hub listening");
        // Machine-readable line for scripts that start the Hub on port 0.
        let scheme = if hub.state().site().secure_cookies() { "https" } else { "http" };
        println!("listening {scheme}://{}", hub.local_addr());
        wait_for_stop_signal().await;
        tracing::info!("stop signal received");
        hub.shutdown().await
    });
    match outcome {
        Ok(()) => code(exit_code::OK),
        Err(error) => {
            tracing::error!(%error, "hub stopped with an error");
            eprintln!("rag-hub: {error}");
            code(error.exit_code())
        }
    }
}

#[cfg(windows)]
async fn wait_for_stop_signal() {
    use tokio::signal::windows;
    let ctrl_c = tokio::signal::ctrl_c();
    match (windows::ctrl_break(), windows::ctrl_close()) {
        (Ok(mut ctrl_break), Ok(mut ctrl_close)) => {
            tokio::select! {
                _ = ctrl_c => {}
                _ = ctrl_break.recv() => {}
                _ = ctrl_close.recv() => {}
            }
        }
        _ => {
            let _ = ctrl_c.await;
        }
    }
}

#[cfg(not(windows))]
async fn wait_for_stop_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(windows)]
fn run_service(args: &HubArgs, service_name: String) -> ExitCode {
    // Logs go to the data root once it is known to be valid.
    let config = match args.resolve() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("rag-hub: {error}");
            return code(exit_code::INVALID_CONFIG);
        }
    };
    let _guard = match logging::init_file(&config.data_root.logs_dir()) {
        Ok(guard) => Some(guard),
        Err(error) => {
            eprintln!("rag-hub: cannot open log directory: {error}");
            None
        }
    };
    match rag_hub::service::run_dispatcher(service_name, config) {
        Ok(()) => code(exit_code::OK),
        Err(error) => {
            tracing::error!(%error, "not started by the Service Control Manager");
            eprintln!(
                "rag-hub: service mode must be started by Windows (use `rag-hub run` for console): {error}"
            );
            code(exit_code::USAGE)
        }
    }
}

#[cfg(not(windows))]
fn run_service(_args: &HubArgs, _service_name: String) -> ExitCode {
    eprintln!("rag-hub: service mode is only available on Windows");
    code(exit_code::USAGE)
}
