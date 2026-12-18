//! Start and stop of the Hub, shared by console and service modes.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rag_core::data_root::DataRoot;
use rag_core::net::{BindError, require_loopback};
use rag_store::{DataRootLock, Store, StoreError};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::server::{AppState, router};

/// How long a stop waits for queued writes before giving up.
pub const WRITER_STOP_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct HubConfig {
    pub data_root: DataRoot,
    pub bind: SocketAddr,
    pub web_dir: Option<PathBuf>,
}

#[derive(Debug, thiserror::Error)]
pub enum HubError {
    #[error(transparent)]
    Bind(#[from] BindError),
    #[error("another Hub process already holds this data root")]
    DataRootLocked,
    #[error("web directory has no index.html: {0}")]
    WebDirInvalid(PathBuf),
    #[error("cannot listen on {addr}: {source}")]
    Listen {
        addr: SocketAddr,
        source: std::io::Error,
    },
    #[error("store: {0}")]
    Store(StoreError),
    #[error("runtime: {0}")]
    Runtime(String),
}

/// Process exit codes, documented in the service runbook.
pub mod exit_code {
    pub const OK: i32 = 0;
    pub const FAILURE: i32 = 1;
    pub const USAGE: i32 = 2;
    pub const DATA_ROOT_LOCKED: i32 = 3;
    pub const INVALID_CONFIG: i32 = 4;
    pub const LISTEN_FAILED: i32 = 5;
}

impl HubError {
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::DataRootLocked => exit_code::DATA_ROOT_LOCKED,
            Self::Bind(_) | Self::WebDirInvalid(_) => exit_code::INVALID_CONFIG,
            Self::Listen { .. } => exit_code::LISTEN_FAILED,
            Self::Store(_) | Self::Runtime(_) => exit_code::FAILURE,
        }
    }
}

pub struct Hub;

/// A started Hub. Dropping it without [`RunningHub::shutdown`] aborts
/// nothing: call `shutdown` to stop cleanly.
pub struct RunningHub {
    addr: SocketAddr,
    state: AppState,
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<Result<(), HubError>>,
}

impl Hub {
    /// Validates the configuration, takes the data root lock, listens, and
    /// opens the store in the background. Readiness stays `not_ready` until
    /// the store is open and stays so if opening fails.
    pub async fn start(config: HubConfig) -> Result<RunningHub, HubError> {
        require_loopback(&config.bind)?;
        if let Some(dir) = &config.web_dir
            && !dir.join("index.html").is_file()
        {
            return Err(HubError::WebDirInvalid(dir.clone()));
        }

        // The lock comes first: a second Hub on the same data root fails
        // here, before it listens or touches the database.
        let lock = Arc::new(DataRootLock::acquire(&config.data_root).map_err(
            |error| match error {
                StoreError::DataRootLocked => HubError::DataRootLocked,
                other => HubError::Store(other),
            },
        )?);

        let listener = TcpListener::bind(config.bind)
            .await
            .map_err(|source| HubError::Listen {
                addr: config.bind,
                source,
            })?;
        let addr = listener.local_addr().map_err(|source| HubError::Listen {
            addr: config.bind,
            source,
        })?;

        let state = AppState::new(crate::build_info());
        let app = router(state.clone(), config.web_dir.as_deref());

        let opener = {
            let state = state.clone();
            let root = config.data_root.clone();
            let lock = Arc::clone(&lock);
            tokio::task::spawn_blocking(move || match Store::open(&root, &lock) {
                Ok(store) => {
                    tracing::info!(schema = store.schema_version(), "store ready");
                    state.set_ready(Arc::new(store));
                }
                Err(error) => {
                    tracing::error!(%error, "store failed to open; readiness stays not_ready");
                    state.set_failed();
                }
            })
        };

        let (stop_tx, stop_rx) = oneshot::channel::<()>();
        let task_state = state.clone();
        let task = tokio::spawn(async move {
            let shutdown_state = task_state.clone();
            let served = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = stop_rx.await;
                    shutdown_state.begin_shutdown();
                    tracing::info!("stop requested; finishing in-flight requests");
                })
                .await;

            // Wait for the store to finish opening, then stop the writer
            // (queued writes complete) before releasing the data root.
            let _ = opener.await;
            let mut result = served.map_err(|error| HubError::Runtime(error.to_string()));
            if let Some(store) = task_state.take_store() {
                let stopped =
                    tokio::task::spawn_blocking(move || store.shutdown(WRITER_STOP_TIMEOUT))
                        .await
                        .map_err(|error| HubError::Runtime(error.to_string()))
                        .and_then(|stopped| stopped.map_err(HubError::Store));
                if let Err(error) = stopped {
                    tracing::error!(%error, "store did not stop cleanly");
                    if result.is_ok() {
                        result = Err(error);
                    }
                }
            }
            drop(lock);
            tracing::info!("hub stopped");
            result
        });

        Ok(RunningHub {
            addr,
            state,
            stop: Some(stop_tx),
            task,
        })
    }
}

impl RunningHub {
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn state(&self) -> &AppState {
        &self.state
    }

    /// Stops accepting connections, finishes in-flight requests and queued
    /// writes, closes the database and releases the data root.
    pub async fn shutdown(mut self) -> Result<(), HubError> {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        (&mut self.task)
            .await
            .map_err(|error| HubError::Runtime(error.to_string()))?
    }
}
