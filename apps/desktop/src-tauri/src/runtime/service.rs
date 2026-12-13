use pivor_client::{ServiceClient, app_log, default_data_dir, start_desktop_service};
use pivor_core::{
    ApiError, ServiceLogLevel, ServiceOrigin, ServiceStart, ServiceStatus, StopServiceRequest,
};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

static SERVICE_STOPPED: AtomicBool = AtomicBool::new(false);

pub static SERVICE_OPERATION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub fn is_stopped() -> bool {
    SERVICE_STOPPED.load(Ordering::SeqCst)
}

pub async fn stop_for_update(
    cancel_active_tasks: bool,
) -> Result<tokio::sync::MutexGuard<'static, ()>, ApiError> {
    let operation = SERVICE_OPERATION.lock().await;
    let data_dir = default_data_dir();
    match pivor_client::stop_desktop_service_for_update(&data_dir, cancel_active_tasks).await {
        Ok(()) => Ok(operation),
        Err(error) if error.code == "service_tasks_changed" => Err(ApiError::new(
            "active_tasks_running",
            "Active tasks changed. Review and confirm again",
        )),
        Err(error) => Err(error),
    }
}

fn desktop_error(error: impl std::fmt::Display) -> ApiError {
    ApiError::new("desktop_error", error.to_string())
}

#[tauri::command]
pub async fn get_service_status() -> Result<ServiceStatus, ApiError> {
    match pivor_client::inspect_service_start(&default_data_dir()).await? {
        Some(
            ServiceStart::Reused(status)
            | ServiceStart::VersionMismatch(status)
            | ServiceStart::Started(status),
        ) => Ok(status),
        None => Err(ApiError::new(
            "service_unavailable",
            "Pivor is offline. Start the service to reconnect",
        )),
    }
}

#[tauri::command]
pub async fn control_service(
    action: String,
    request: Option<StopServiceRequest>,
) -> Result<Option<ServiceStart>, ApiError> {
    let label = match action.as_str() {
        "start" => "Start service",
        "switch" => "Switch service version",
        "stop" => "Stop service",
        "restart" => "Restart service",
        _ => return Err(ApiError::new("invalid_request", "Unknown service action")),
    };
    let _operation = SERVICE_OPERATION.lock().await;
    let data_dir = default_data_dir();
    let _ = app_log::append(
        &data_dir,
        ServiceLogLevel::Info,
        "desktop/runtime",
        "Service action requested",
        Some(label),
    );
    let result = control_service_operation(&data_dir, &action, request).await;
    let (level, message) = if result.is_ok() {
        (ServiceLogLevel::Info, "Service action completed")
    } else {
        (ServiceLogLevel::Error, "Service action failed")
    };
    let _ = app_log::append(&data_dir, level, "desktop/runtime", message, Some(label));
    result
}

async fn control_service_operation(
    data_dir: &Path,
    action: &str,
    request: Option<StopServiceRequest>,
) -> Result<Option<ServiceStart>, ApiError> {
    let executable = if action == "stop" {
        None
    } else {
        Some(crate::cli_path()?)
    };
    if action != "start" {
        let request = request.ok_or_else(|| {
            ApiError::new(
                "invalid_request",
                "Review the active tasks and confirm the action first",
            )
        })?;
        if action == "switch" {
            pivor_client::stop_for_switch(data_dir, &request).await?;
        } else {
            let client = ServiceClient::for_desktop(data_dir).await?;
            let health = client.health().await?;
            if health.origin != ServiceOrigin::Desktop {
                return Err(ApiError::new(
                    "external_service",
                    "This service is not managed by the desktop app. Use pivor stop in a terminal",
                ));
            }
            if health.instance_id != request.instance_id {
                return Err(ApiError::new(
                    "instance_mismatch",
                    "The service changed. Review and confirm again",
                ));
            }
            client.stop_service(&request).await?;
            pivor_client::wait_for_service_stop(data_dir, &request.instance_id).await?;
        }
        SERVICE_STOPPED.store(true, Ordering::SeqCst);
    }
    let Some(executable) = executable else {
        return Ok(None);
    };
    let result = start_desktop_service(data_dir, &executable).await?;
    SERVICE_STOPPED.store(false, Ordering::SeqCst);
    Ok(Some(result))
}

#[tauri::command]
pub async fn open_data_directory() -> Result<(), ApiError> {
    let directory = default_data_dir();
    let result = if directory.is_dir() {
        open_system_path(&directory).await
    } else {
        Err(ApiError::new(
            "directory_missing",
            "The data directory has not been created",
        ))
    };
    result.inspect_err(|error| {
        let _ = app_log::append(
            &directory,
            ServiceLogLevel::Warn,
            "desktop/runtime",
            "Could not open the data directory",
            Some(&error.code),
        );
    })
}

#[tauri::command]
pub async fn open_service_log() -> Result<(), ApiError> {
    let directory = default_data_dir();
    let result = async {
        let data_dir = directory.clone();
        let path = tokio::task::spawn_blocking(move || app_log::ensure_file(&data_dir))
            .await
            .map_err(desktop_error)?
            .map_err(desktop_error)?;
        open_system_path(&path).await
    }
    .await;
    result.inspect_err(|error| {
        let _ = app_log::append(
            &directory,
            ServiceLogLevel::Warn,
            "desktop/runtime",
            "Could not open the application log",
            Some(&error.code),
        );
    })
}

#[cfg(not(windows))]
async fn open_system_path(path: &Path) -> Result<(), ApiError> {
    let executable = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let path = tokio::fs::canonicalize(path).await.map_err(desktop_error)?;
    let mut child = tokio::process::Command::new(executable)
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(desktop_error)?;
    match tokio::time::timeout(Duration::from_secs(2), child.wait()).await {
        Ok(status) => {
            let status = status.map_err(desktop_error)?;
            if status.success() {
                Ok(())
            } else {
                Err(ApiError::new(
                    "open_path_failed",
                    format!("The default app failed to open the file ({status})"),
                ))
            }
        }
        Err(_) => {
            tokio::spawn(async move {
                let _ = child.wait().await;
            });
            Ok(())
        }
    }
}

#[cfg(windows)]
async fn open_system_path(path: &Path) -> Result<(), ApiError> {
    use std::{os::windows::ffi::OsStrExt, ptr};

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            window: *mut std::ffi::c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> isize;
    }

    let file: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            ptr::null(),
            file.as_ptr(),
            ptr::null(),
            ptr::null(),
            1,
        )
    };
    if result > 32 {
        Ok(())
    } else {
        Err(ApiError::new(
            "open_path_failed",
            format!("The default app failed to open the file (system code {result})"),
        ))
    }
}
