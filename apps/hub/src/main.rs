use std::process::ExitCode;

use std::io::Read;

use clap::{Parser, Subcommand};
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
        } => create_operator(&data_root, &login, display_name.as_deref(), password_stdin),
    }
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

fn create_operator(
    data_root: &DataRootArg,
    login: &str,
    display_name: Option<&str>,
    password_stdin: bool,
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
    match rag_hub::admin::create_operator(&root, login, display_name.unwrap_or(login), &password) {
        Ok(user) => {
            println!("created operator {} ({})", user.login, user.id);
            code(exit_code::OK)
        }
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
    logging::init_console();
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
