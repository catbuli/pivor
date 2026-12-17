mod adapters;
mod clis;
mod connections;
mod diagnostics;
mod diff;
mod executables;
mod files;
mod git;
mod http;
mod ipc;
mod manager;
pub mod mcp;
mod models;
mod process;
mod scheduler;
mod service_log;
mod storage;
mod task_failure;
mod task_stream;
mod worktree;

use http::{ApiResult, router};

#[cfg(feature = "test-fixtures")]
pub use ipc::ipc_dir;

use fs2::FileExt;
use manager::TaskManager;
use pivor_core::*;
use service_log::{ServiceLog, record};
use std::{
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio_util::sync::CancellationToken;

pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
pub(crate) fn internal<E: std::fmt::Display + 'static>(error: E) -> ApiError {
    record(
        ServiceLogLevel::Error,
        "service/internal",
        "Internal service operation failed",
        Some(format!(
            "internal_error | {}",
            service_log::error_detail(&error)
        )),
    );
    ApiError::new(
        "internal_error",
        "Service operation failed. Check the application log",
    )
}

#[derive(Clone)]
struct AppState {
    manager: TaskManager,
    discovery: Arc<Discovery>,
    data_dir: PathBuf,
    stop: CancellationToken,
    connection_lock: Arc<tokio::sync::Mutex<()>>,
    store: storage::Store,
    log: Arc<ServiceLog>,
    started_at: String,
}

pub async fn serve(data_dir: PathBuf) -> Result<(), ApiError> {
    run_service(data_dir, ServiceOrigin::Cli, |manager| manager).await
}

#[cfg(feature = "test-fixtures")]
pub async fn serve_with_fixture_prerequisite(
    data_dir: PathBuf,
    prompt: String,
) -> Result<(), ApiError> {
    run_service(data_dir, ServiceOrigin::Cli, |manager| {
        manager.with_fixture_prerequisite(prompt)
    })
    .await
}

#[cfg(feature = "test-fixtures")]
pub async fn serve_with_fixture_summary_timeout(
    data_dir: PathBuf,
    timeout: std::time::Duration,
) -> Result<(), ApiError> {
    run_service(data_dir, ServiceOrigin::Cli, |manager| {
        manager.with_fixture_summary_timeout(timeout)
    })
    .await
}

pub async fn serve_desktop(data_dir: PathBuf) -> Result<(), ApiError> {
    if !matches!(pivor_client::desktop_running(&data_dir), Ok(true)) {
        return Err(ApiError::new(
            "desktop_unavailable",
            "The desktop app is not running",
        ));
    }
    run_service(data_dir, ServiceOrigin::Desktop, |manager| manager).await
}

async fn run_service(
    data_dir: PathBuf,
    origin: ServiceOrigin,
    configure_manager: impl FnOnce(TaskManager) -> TaskManager,
) -> Result<(), ApiError> {
    let mut log = ServiceLog::new(data_dir.clone());
    log.stderr = origin == ServiceOrigin::Cli || cfg!(debug_assertions);
    let log = Arc::new(log);
    let shutdown = CancellationToken::new();
    let mut service = std::pin::pin!(service_log::CURRENT.scope(
        log.clone(),
        serve_instance(data_dir, log, origin, shutdown.clone(), configure_manager),
    ));
    tokio::select! {
        result = &mut service => result,
        _ = shutdown_signal() => {
            shutdown.cancel();
            service.await
        }
    }
}

fn startup_failure(reason: &'static str, error: ApiError) -> ApiError {
    let detail = format!("{reason} | {}", error.code);
    record(
        ServiceLogLevel::Error,
        "service/lifecycle",
        "Startup failed",
        Some(detail),
    );
    error
}

async fn serve_instance(
    data_dir: PathBuf,
    log: Arc<ServiceLog>,
    origin: ServiceOrigin,
    shutdown: CancellationToken,
    configure_manager: impl FnOnce(TaskManager) -> TaskManager,
) -> Result<(), ApiError> {
    let prepare_error =
        |error| startup_failure("Could not prepare the data directory", internal(error));
    pivor_client::app_log::ensure_file(&data_dir).map_err(prepare_error)?;
    std::fs::create_dir_all(data_dir.join("logs")).map_err(prepare_error)?;
    let data_dir = std::fs::canonicalize(data_dir).map_err(prepare_error)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(0o700))
            .map_err(prepare_error)?;
    }
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(data_dir.join("service.lock"))
        .map_err(|error| {
            startup_failure("Could not open the service instance lock", internal(error))
        })?;
    FileExt::try_lock_exclusive(&lock).map_err(|error| {
        if error.raw_os_error() == fs2::lock_contended_error().raw_os_error() {
            let reason = "A service is already running for this data directory";
            record(ServiceLogLevel::Info, "service/lifecycle", reason, None);
            ApiError::new("already_running", reason)
        } else {
            startup_failure(
                "Could not acquire the service instance lock",
                internal(error),
            )
        }
    })?;
    let result = serve_locked(data_dir, log, origin, shutdown, configure_manager).await;
    FileExt::unlock(&lock).map_err(internal)?;
    result
}

async fn serve_locked(
    data_dir: PathBuf,
    log: Arc<ServiceLog>,
    origin: ServiceOrigin,
    stop: CancellationToken,
    configure_manager: impl FnOnce(TaskManager) -> TaskManager,
) -> Result<(), ApiError> {
    let store = storage::Store::open(&data_dir.join("pivor.sqlite3"))
        .await
        .map_err(|error| startup_failure("Could not open the task database", error))?;
    manager::clean_summary_workspaces(&data_dir);
    files::clear_runtime_files(&data_dir);
    let manager = configure_manager(TaskManager::new(
        store.clone(),
        data_dir.clone(),
        log.clone(),
        origin,
    ));
    manager
        .restore_unconfirmed_directories()
        .await
        .map_err(|error| startup_failure("Could not restore task directory protection", error))?;
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|error| startup_failure("Could not bind the local listener", internal(error)))?;
    let address = listener
        .local_addr()
        .map_err(|error| startup_failure("Could not read the listener address", internal(error)))?;
    let new_token = || {
        format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        )
    };
    let discovery = Arc::new(Discovery {
        endpoint: format!("http://{address}"),
        token: new_token(),
        mcp_token: new_token(),
        instance_id: uuid::Uuid::new_v4().to_string(),
        pid: std::process::id(),
        api_version: SERVICE_COMPAT_VERSION,
    });
    let state = AppState {
        manager: manager.clone(),
        discovery: discovery.clone(),
        data_dir: data_dir.clone(),
        stop: stop.clone(),
        connection_lock: Arc::new(tokio::sync::Mutex::new(())),
        store,
        log: log.clone(),
        started_at: now(),
    };
    write_discovery(&data_dir, &discovery)
        .map_err(|error| startup_failure("Could not save service discovery information", error))?;
    record(
        ServiceLogLevel::Info,
        "service/lifecycle",
        "Background service started",
        Some(format!(
            "Pivor {} | {}",
            env!("CARGO_PKG_VERSION"),
            discovery.endpoint
        )),
    );
    let maintenance_manager = manager.clone();
    let maintenance_stop = stop.clone();
    let maintenance_shutdown = stop.clone();
    let maintenance = tokio::spawn(service_log::CURRENT.scope(log.clone(), async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(3600));
        loop {
            tokio::select! {
                _ = maintenance_stop.cancelled() => break,
                _ = interval.tick() => {
                    if let Err(error) = maintenance_manager.cleanup_retained_history().await {
                        record(ServiceLogLevel::Error, "service/history", "Scheduled task history cleanup failed", Some(error.code));
                    }
                }
            }
        }
    }));
    let data_dir_for_shutdown = data_dir.clone();
    let result = axum::serve(listener, router(state))
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = stop.cancelled() => {},
                _ = wait_for_desktop_exit(&data_dir_for_shutdown, &manager), if origin == ServiceOrigin::Desktop => stop.cancel(),
            }
            manager.shutdown().await;
        })
        .await
        .map_err(internal);
    maintenance_shutdown.cancel();
    let _ = maintenance.await;
    if result.is_ok() {
        record(
            ServiceLogLevel::Info,
            "service/lifecycle",
            "Background service stopped",
            None,
        );
    }
    if std::fs::read(data_dir.join("runtime.json"))
        .ok()
        .and_then(|data| serde_json::from_slice::<Discovery>(&data).ok())
        .is_some_and(|current| current.instance_id == discovery.instance_id)
    {
        let _ = std::fs::remove_file(data_dir.join("runtime.json"));
    }
    result
}

async fn wait_for_desktop_exit(data_dir: &Path, manager: &TaskManager) {
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        if matches!(pivor_client::desktop_running(data_dir), Ok(false))
            && manager.prepare_shutdown(Vec::new()).await.is_ok()
        {
            return;
        }
    }
}

fn write_discovery(data_dir: &Path, discovery: &Discovery) -> Result<(), ApiError> {
    use std::io::Write;
    let path = data_dir.join("runtime.json.tmp");
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file: File = options.open(&path).map_err(internal)?;
    file.write_all(&serde_json::to_vec_pretty(discovery).map_err(internal)?)
        .map_err(internal)?;
    file.sync_all().map_err(internal)?;
    std::fs::rename(path, data_dir.join("runtime.json")).map_err(internal)
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        if let (Ok(mut terminate), Ok(mut hangup)) = (
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()),
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup()),
        ) {
            tokio::select! { _ = terminate.recv() => {}, _ = hangup.recv() => {}, _ = tokio::signal::ctrl_c() => {} }
        } else {
            let _ = tokio::signal::ctrl_c().await;
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

fn log_operation_failure(target: &'static str, summary: &'static str, error: &ApiError) {
    let level = match error.code.as_str() {
        "storage_error" | "internal_error" => ServiceLogLevel::Error,
        _ => ServiceLogLevel::Warn,
    };
    record(level, target, summary, Some(error.code.clone()));
}
