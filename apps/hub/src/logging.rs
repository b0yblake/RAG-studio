//! Logging. Console mode writes to stderr; service mode writes daily files
//! under `<data root>\logs`. Logs carry metadata only: no request bodies,
//! secrets or document text.

use std::path::Path;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::EnvFilter;

pub const LOG_ENV: &str = "RAG_HUB_LOG";

fn filter() -> EnvFilter {
    EnvFilter::try_from_env(LOG_ENV).unwrap_or_else(|_| EnvFilter::new("info"))
}

/// Standard error may be a pipe whose reader has stopped: writing to it
/// directly would then stop every request. A queue stands in between, and
/// drops lines when it is full. The guard must live until the process ends,
/// or the last lines are lost.
pub fn init_console() -> WorkerGuard {
    let (writer, guard) = tracing_appender::non_blocking(std::io::stderr());
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter())
        .with_writer(writer)
        .try_init();
    guard
}

/// The guard must live until the process ends, or the last lines are lost.
pub fn init_file(logs_dir: &Path) -> std::io::Result<WorkerGuard> {
    std::fs::create_dir_all(logs_dir)?;
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("hub")
        .filename_suffix("log")
        .max_log_files(14)
        .build(logs_dir)
        .map_err(std::io::Error::other)?;
    let (writer, guard) = tracing_appender::non_blocking(appender);
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter())
        .with_ansi(false)
        .with_writer(writer)
        .try_init();
    Ok(guard)
}
