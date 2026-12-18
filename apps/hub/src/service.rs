//! Windows Service mode. The Service Control Manager starts
//! `rag-hub.exe service ...`; the same [`Hub`] runtime runs inside, and a
//! Stop or Shutdown control triggers the same clean stop as Ctrl+C.

use std::ffi::OsString;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tokio::sync::Notify;
use windows_service::service::{
    ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::{define_windows_service, service_dispatcher};

use crate::runtime::{Hub, HubConfig, HubError, WRITER_STOP_TIMEOUT};

pub const DEFAULT_SERVICE_NAME: &str = "RAGStudioHub";

static LAUNCH: OnceLock<(String, HubConfig)> = OnceLock::new();

define_windows_service!(ffi_service_main, service_main);

/// Hands the process to the Service Control Manager. Returns an error when
/// the executable was not started by the SCM.
pub fn run_dispatcher(name: String, config: HubConfig) -> windows_service::Result<()> {
    let _ = LAUNCH.set((name.clone(), config));
    service_dispatcher::start(name, ffi_service_main)
}

fn service_main(_arguments: Vec<OsString>) {
    let Some((name, config)) = LAUNCH.get() else {
        return;
    };
    if let Err(error) = run_service(name, config.clone()) {
        tracing::error!(%error, "service control failed");
    }
}

fn run_service(name: &str, config: HubConfig) -> windows_service::Result<()> {
    let stop = Arc::new(Notify::new());
    let handler_stop = Arc::clone(&stop);
    let status = service_control_handler::register(name, move |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            handler_stop.notify_one();
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    })?;

    let report = |state: ServiceState,
                  accepted: ServiceControlAccept,
                  exit: ServiceExitCode,
                  wait: Duration| {
        status.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: accepted,
            exit_code: exit,
            checkpoint: 0,
            wait_hint: wait,
            process_id: None,
        })
    };

    report(
        ServiceState::StartPending,
        ServiceControlAccept::empty(),
        ServiceExitCode::Win32(0),
        Duration::from_secs(15),
    )?;

    let outcome: Result<(), HubError> = (|| {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|error| HubError::Runtime(error.to_string()))?;
        runtime.block_on(async {
            let hub = Hub::start(config).await?;
            tracing::info!(addr = %hub.local_addr(), version = env!("CARGO_PKG_VERSION"), "hub service running");
            if let Err(error) = report(
                ServiceState::Running,
                ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
                ServiceExitCode::Win32(0),
                Duration::ZERO,
            ) {
                tracing::error!(%error, "cannot report running state");
            }
            stop.notified().await;
            tracing::info!("stop control received");
            if let Err(error) = report(
                ServiceState::StopPending,
                ServiceControlAccept::empty(),
                ServiceExitCode::Win32(0),
                WRITER_STOP_TIMEOUT + Duration::from_secs(5),
            ) {
                tracing::error!(%error, "cannot report stop pending");
            }
            hub.shutdown().await
        })
    })();

    let exit = match &outcome {
        Ok(()) => ServiceExitCode::Win32(0),
        Err(error) => {
            tracing::error!(%error, "hub service stopped with an error");
            // Non-zero exit lets SCM recovery actions restart the service.
            ServiceExitCode::ServiceSpecific(u32::try_from(error.exit_code()).unwrap_or(1))
        }
    };
    report(
        ServiceState::Stopped,
        ServiceControlAccept::empty(),
        exit,
        Duration::ZERO,
    )
}
