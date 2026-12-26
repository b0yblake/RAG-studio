//! Start and stop of the Hub, shared by console and service modes.
//!
//! The Hub runs its own accept loop instead of `axum::serve` so that it can
//! drop connections from addresses outside the allowed subnets before any
//! TLS work, bound the TLS handshake and header read times, cap the number
//! of open connections and pass the peer address to the router.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::Request;
use hyper::body::Incoming;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::server::graceful::GracefulShutdown;
use hyper_util::service::TowerToHyperService;
use ipnet::IpNet;
use rag_core::data_root::DataRoot;
use rag_core::net::{BindError, require_loopback};
use rag_store::{DataRootLock, Store, StoreError};
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, oneshot, watch};
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;
use tower::ServiceExt;

use crate::mcp_routes::OAuth;
use crate::server::{AppState, PeerAddr, router};
use crate::site::{PeerFilter, PublicOrigin, Site};

/// How long a stop waits for queued writes before giving up.
pub const WRITER_STOP_TIMEOUT: Duration = Duration::from_secs(30);
/// A client must finish the TLS handshake within this time.
pub const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// A client must send complete request headers within this time.
pub const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);
/// Open connections beyond this are closed at accept.
pub const MAX_CONNECTIONS: usize = 256;
/// Request line plus headers; larger requests are refused (431).
pub const MAX_HEADER_BYTES: usize = 16 * 1024;
/// In-flight requests get this long to finish after a stop.
pub const DRAIN_TIMEOUT: Duration = Duration::from_secs(20);

/// Settings of the `lan` profile, all checked before the Hub starts.
#[derive(Debug)]
pub struct LanSettings {
    pub tls: Arc<rustls::ServerConfig>,
    pub origin: PublicOrigin,
    pub subnets: Vec<IpNet>,
    /// MCP over HTTPS for AI clients that sign in with OAuth (L09); `None`
    /// leaves it off.
    pub oauth: Option<Arc<OAuth>>,
}

#[derive(Debug, Clone)]
pub enum NetProfile {
    /// Loopback HTTP (development, tests, L01 service check).
    Dev,
    /// HTTPS, public origin, allowed subnets.
    Lan(Arc<LanSettings>),
}

#[derive(Debug, Clone)]
pub struct HubConfig {
    pub data_root: DataRoot,
    pub bind: SocketAddr,
    pub web_dir: Option<PathBuf>,
    pub net: NetProfile,
}

#[derive(Debug, thiserror::Error)]
pub enum HubError {
    #[error(transparent)]
    Bind(#[from] BindError),
    #[error("another Hub process already holds this data root")]
    DataRootLocked,
    #[error("web directory has no index.html: {0}")]
    WebDirInvalid(PathBuf),
    #[error(
        "the lan profile needs an active Hub operator; create one with `rag-hub admin create-operator` while the Hub is stopped"
    )]
    NoOperator,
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
            Self::Bind(_) | Self::WebDirInvalid(_) | Self::NoOperator => exit_code::INVALID_CONFIG,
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

fn open_store(root: &DataRoot, lock: &DataRootLock) -> Result<Store, StoreError> {
    let store = Store::open(root, lock)?;
    tracing::info!(schema = store.schema_version(), "store ready");
    Ok(store)
}

impl Hub {
    /// Validates the configuration, takes the data root lock and listens.
    /// `dev` opens the store in the background (readiness stays
    /// `not_ready` until it is open). `lan` opens it first and refuses to
    /// listen without an active Hub operator.
    pub async fn start(config: HubConfig) -> Result<RunningHub, HubError> {
        if matches!(config.net, NetProfile::Dev) {
            require_loopback(&config.bind)?;
        }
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

        let early_store = match &config.net {
            NetProfile::Dev => None,
            NetProfile::Lan(_) => {
                let root = config.data_root.clone();
                let lock = Arc::clone(&lock);
                let store = tokio::task::spawn_blocking(move || {
                    let store = open_store(&root, &lock)?;
                    let operators =
                        store.read(|conn| Ok(rag_auth::accounts::count_active_operators(conn)?))?;
                    Ok::<_, StoreError>((store, operators))
                })
                .await
                .map_err(|error| HubError::Runtime(error.to_string()))?
                .map_err(HubError::Store)?;
                if store.1 == 0 {
                    let _ = store.0.shutdown(WRITER_STOP_TIMEOUT);
                    return Err(HubError::NoOperator);
                }
                Some(Arc::new(store.0))
            }
        };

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

        let (site, filter, acceptor) = match &config.net {
            NetProfile::Dev => (Site::dev(addr.port()), PeerFilter::LoopbackOnly, None),
            NetProfile::Lan(lan) => (
                Site::lan(&lan.origin),
                PeerFilter::Subnets(Arc::new(lan.subnets.clone())),
                Some(TlsAcceptor::from(Arc::clone(&lan.tls))),
            ),
        };
        let state = AppState::new(crate::build_info(), site);
        state.models().set_dir(config.data_root.models_dir());
        if let NetProfile::Lan(lan) = &config.net
            && let Some(oauth) = &lan.oauth
        {
            tracing::info!(issuer = oauth.issuer.id(), "MCP over HTTPS is on");
            state.set_oauth(Arc::clone(oauth));
        }
        let app = router(state.clone(), config.web_dir.as_deref());

        // The embedding model loads after the store, in the background: the
        // Hub is ready (keyword search) before the model is.
        let opener = match early_store {
            Some(store) => {
                state.set_ready(store);
                let state = state.clone();
                Some(tokio::task::spawn_blocking(move || {
                    crate::models::load_active(&state);
                }))
            }
            None => {
                let state = state.clone();
                let root = config.data_root.clone();
                let lock = Arc::clone(&lock);
                Some(tokio::task::spawn_blocking(move || {
                    match open_store(&root, &lock) {
                        Ok(store) => {
                            state.set_ready(Arc::new(store));
                            crate::models::load_active(&state);
                        }
                        Err(error) => {
                            tracing::error!(%error, "store failed to open; readiness stays not_ready");
                            state.set_failed();
                        }
                    }
                }))
            }
        };

        let (stop_tx, stop_rx) = oneshot::channel::<()>();
        let (worker_stop, worker_stop_rx) = watch::channel(false);
        let worker = crate::jobs::spawn(
            state.clone(),
            worker_stop_rx.clone(),
            crate::jobs::fail_point_from_env(),
        );
        let embedder = crate::embed_jobs::spawn(state.clone(), worker_stop_rx.clone());
        let cleaner = crate::cleanup::spawn(state.clone(), worker_stop_rx);
        let task_state = state.clone();
        let task = tokio::spawn(async move {
            serve(listener, app, filter, acceptor, stop_rx, task_state.clone()).await;

            // Wait for the store to finish opening and for the worker to
            // finish its step, then stop the writer (queued writes
            // complete) before releasing the data root.
            if let Some(opener) = opener {
                let _ = opener.await;
            }
            let _ = worker_stop.send(true);
            let _ = worker.await;
            let _ = embedder.await;
            let _ = cleaner.await;
            // No request is left: end the reranking thread, so that no
            // inference runs while the process exits.
            let closing = task_state.clone();
            let _ = tokio::task::spawn_blocking(move || closing.models().rerankers().close()).await;
            let mut result = Ok(());
            if let Some(store) = task_state.take_store() {
                let stopped =
                    tokio::task::spawn_blocking(move || store.shutdown(WRITER_STOP_TIMEOUT))
                        .await
                        .map_err(|error| HubError::Runtime(error.to_string()))
                        .and_then(|stopped| stopped.map_err(HubError::Store));
                if let Err(error) = stopped {
                    tracing::error!(%error, "store did not stop cleanly");
                    result = Err(error);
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

/// Accepts connections until `stop` fires, then lets in-flight requests
/// finish (bounded by [`DRAIN_TIMEOUT`]).
async fn serve(
    listener: TcpListener,
    app: axum::Router,
    filter: PeerFilter,
    acceptor: Option<TlsAcceptor>,
    mut stop: oneshot::Receiver<()>,
    state: AppState,
) {
    let graceful = GracefulShutdown::new();
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let (tcp, peer) = tokio::select! {
            _ = &mut stop => break,
            accepted = listener.accept() => match accepted {
                Ok(pair) => pair,
                Err(error) => {
                    // Usually a transient resource error; do not spin.
                    tracing::warn!(%error, "accept failed");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
        };
        if !filter.allows(peer) {
            tracing::debug!(peer = %peer.ip(), "connection from a non-allowed address dropped");
            continue;
        }
        let Ok(slot) = Arc::clone(&slots).try_acquire_owned() else {
            tracing::warn!("connection limit reached; connection dropped");
            continue;
        };
        let _ = tcp.set_nodelay(true);
        let service = TowerToHyperService::new(app.clone().map_request(
            move |mut request: Request<Incoming>| {
                request.extensions_mut().insert(PeerAddr(peer));
                request
            },
        ));
        let watcher = graceful.watcher();
        let acceptor = acceptor.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let mut builder = hyper::server::conn::http1::Builder::new();
            builder
                .timer(TokioTimer::new())
                .header_read_timeout(HEADER_READ_TIMEOUT)
                .max_buf_size(MAX_HEADER_BYTES.max(8192));
            let served = match acceptor {
                None => {
                    watcher
                        .watch(builder.serve_connection(TokioIo::new(tcp), service))
                        .await
                }
                Some(acceptor) => {
                    match tokio::time::timeout(TLS_HANDSHAKE_TIMEOUT, acceptor.accept(tcp)).await {
                        Ok(Ok(stream)) => {
                            watcher
                                .watch(builder.serve_connection(TokioIo::new(stream), service))
                                .await
                        }
                        Ok(Err(error)) => {
                            tracing::debug!(peer = %peer.ip(), %error, "TLS handshake failed");
                            return;
                        }
                        Err(_) => {
                            tracing::debug!(peer = %peer.ip(), "TLS handshake timed out");
                            return;
                        }
                    }
                }
            };
            if let Err(error) = served {
                tracing::debug!(%error, "connection ended with an error");
            }
        });
    }
    drop(listener);
    state.begin_shutdown();
    tracing::info!("stop requested; finishing in-flight requests");
    if tokio::time::timeout(DRAIN_TIMEOUT, graceful.shutdown())
        .await
        .is_err()
    {
        tracing::warn!("in-flight requests did not finish in time");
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
