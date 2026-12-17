use pivor_client::{ServiceClient, app_log, default_data_dir};
use pivor_core::*;
use std::{process::Stdio, time::Duration};

mod i18n;
#[cfg(target_os = "macos")]
mod macos_notifications;
mod runtime;
mod service_log_stream;
mod task_stream;
mod updates;

use tauri::Manager;

#[derive(serde::Serialize)]
struct Snapshot {
    health: Health,
    settings: Settings,
    clis: Vec<CliStatus>,
    cli_path: String,
}

fn cli_path() -> Result<std::path::PathBuf, ApiError> {
    let name = if cfg!(windows) { "pivor.exe" } else { "pivor" };
    let path = std::env::current_exe()
        .map_err(|error| ApiError::new("startup_failed", error.to_string()))?
        .parent()
        .ok_or_else(|| ApiError::new("startup_failed", "Could not locate the service executable"))?
        .join(name);
    if path.is_file() {
        return Ok(path);
    }
    Err(ApiError::new(
        "startup_failed",
        "Service executable not found. Build pivor-cli first or use the complete app bundle with the sidecar",
    ))
}

async fn service_client() -> Result<ServiceClient, ApiError> {
    let _operation = runtime::service::SERVICE_OPERATION.lock().await;
    ServiceClient::for_desktop(&default_data_dir()).await
}

#[tauri::command]
fn desktop_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[tauri::command]
async fn check_for_updates() -> Result<UpdateCheckResult, ApiError> {
    use pivor_client::updates::{UpdateTarget, check_for_updates};

    let mut result = check_for_updates(desktop_version(), None, UpdateTarget::Desktop).await?;
    result.updater_available &= updates::update_pubkey().is_some();
    Ok(result)
}

#[tauri::command]
fn local_changelog() -> &'static str {
    include_str!("../../../../CHANGELOG.md")
}

#[tauri::command]
async fn open_external_url(url: String) -> Result<(), ApiError> {
    let url = tauri::Url::parse(&url)
        .ok()
        .filter(|parsed| {
            url.strip_prefix("https://")
                .is_some_and(|rest| !rest.starts_with('/'))
                && !url.contains(['\\', '\r', '\n', '\t'])
                && parsed.host_str().is_some()
                && parsed.username().is_empty()
                && parsed.password().is_none()
        })
        .ok_or_else(|| {
            ApiError::new(
                "invalid_external_url",
                "Only valid HTTPS URLs can be opened",
            )
        })?;

    #[cfg(windows)]
    let mut command = {
        let mut command = tokio::process::Command::new("cmd.exe");
        command
            .args(["/D", "/V:ON", "/C"])
            .env("PIVOR_EXTERNAL_URL", url.as_str())
            .raw_arg(r#"start "" "!PIVOR_EXTERNAL_URL!""#);
        command
    };
    #[cfg(not(windows))]
    let mut command = {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let mut command = tokio::process::Command::new(opener);
        command.arg(url.as_str());
        command
    };
    let open_error = || {
        ApiError::new(
            "open_url_failed",
            "Could not open the link in the default browser",
        )
    };
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| open_error())?;
    match tokio::time::timeout(Duration::from_secs(2), child.wait()).await {
        Ok(Ok(status)) if status.success() => Ok(()),
        Ok(_) => Err(open_error()),
        Err(_) => {
            tokio::spawn(async move {
                let _ = child.wait().await;
            });
            Ok(())
        }
    }
}

#[tauri::command]
async fn snapshot() -> Result<Snapshot, ApiError> {
    let client = service_client().await?;
    let health = client.health().await?;
    let cli_path = match &health.mcp_command {
        Some(path) => path.clone(),
        None => cli_path()?.to_string_lossy().into_owned(),
    };
    Ok(Snapshot {
        health,
        settings: client.settings().await?,
        clis: client.clis().await?,
        cli_path,
    })
}
#[tauri::command]
async fn save_settings(settings: Settings) -> Result<Settings, ApiError> {
    service_client().await?.save_settings(&settings).await
}
#[tauri::command]
async fn answer_approval(id: String, response: ApprovalResponse) -> Result<(), ApiError> {
    service_client()
        .await?
        .answer_approval(&id, &response)
        .await
}
#[tauri::command]
async fn cancel_task(id: String) -> Result<TaskRecord, ApiError> {
    service_client().await?.cancel(&id).await
}

#[tauri::command]
async fn list_sessions(
    request: ListSessionsRequest,
    kind: Option<TaskKind>,
) -> Result<SessionList, ApiError> {
    service_client()
        .await?
        .sessions_by_kind(&request, kind.unwrap_or_default())
        .await
}

#[tauri::command]
async fn get_session(
    request: GetSessionRequest,
    kind: Option<TaskKind>,
) -> Result<SessionDetail, ApiError> {
    service_client()
        .await?
        .session_by_kind(&request, kind.unwrap_or_default())
        .await
}

#[tauri::command]
async fn get_task(id: String, query: Option<TaskQuery>) -> Result<TaskRecord, ApiError> {
    let client = service_client().await?;
    match query {
        Some(query) => client.task_view(&id, &query).await,
        None => client.task(&id).await,
    }
}

#[tauri::command]
async fn history_usage() -> Result<HistoryUsage, ApiError> {
    service_client().await?.history_usage().await
}

#[tauri::command]
async fn get_tasks(kind: Option<TaskKind>) -> Result<Vec<TaskRecord>, ApiError> {
    let client = service_client().await?;
    match kind {
        Some(kind) => client.tasks_by_kind(kind).await,
        None => client.active_tasks().await,
    }
}

#[tauri::command]
async fn task_diff(id: String) -> Result<TaskDiffSummary, ApiError> {
    service_client().await?.task_diff(&id).await
}

#[tauri::command]
async fn session_worktree(id: String) -> Result<SessionWorktreeStatus, ApiError> {
    service_client().await?.session_worktree(&id).await
}

#[tauri::command]
async fn cleanup_session_worktree(
    id: String,
    request: CleanupWorktreeRequest,
) -> Result<(), ApiError> {
    service_client()
        .await?
        .cleanup_session_worktree(&id, &request)
        .await
}

#[tauri::command]
async fn preview_history_cleanup(
    request: PreviewHistoryCleanupRequest,
) -> Result<HistoryCleanupPreview, ApiError> {
    service_client()
        .await?
        .preview_history_cleanup(&request)
        .await
}

#[tauri::command]
async fn cleanup_history(request: CleanupHistoryRequest) -> Result<HistoryCleanupResult, ApiError> {
    service_client().await?.cleanup_history(&request).await
}

#[tauri::command]
async fn scan_mcp_clients(refresh: Option<bool>) -> Result<Vec<McpClientStatus>, ApiError> {
    let client = service_client().await?;
    if refresh == Some(false) {
        client.current_connections().await
    } else {
        client.connections().await
    }
}

#[tauri::command]
async fn discover_executables(
    request: DiscoverExecutablesRequest,
) -> Result<ExecutableCandidates, ApiError> {
    service_client().await?.discover_executables(&request).await
}

#[tauri::command]
async fn discover_cli_models(
    request: DiscoverCliModelsRequest,
) -> Result<CliModelCatalog, ApiError> {
    service_client().await?.discover_cli_models(&request).await
}

#[tauri::command]
async fn cli_login(request: CliLoginRequest) -> Result<CliLoginResult, ApiError> {
    service_client().await?.cli_login(&request).await
}

#[tauri::command]
async fn cli_account(request: CliAccountRequest) -> Result<Option<String>, ApiError> {
    service_client().await?.cli_account(&request).await
}

#[tauri::command]
async fn cli_logout(request: CliAccountRequest) -> Result<(), ApiError> {
    service_client().await?.cli_logout(&request).await
}

#[tauri::command]
async fn install_mcp(request: InstallMcpRequest) -> Result<InstallMcpResult, ApiError> {
    service_client().await?.install_mcp(&request).await
}

#[tauri::command]
async fn check_mcp(request: DiagnoseMcpRequest) -> Result<McpClientStatus, ApiError> {
    service_client().await?.check_mcp(&request).await
}

pub fn run() {
    let mut context = tauri::generate_context!();
    updates::configure(context.config_mut());
    #[cfg(target_os = "macos")]
    let context = {
        use tauri::window::{Effect, EffectState, EffectsBuilder};

        let mut context = context;
        for window in &mut context.config_mut().app.windows {
            window.transparent = true;
            window.background_color = Some(tauri::window::Color(0, 0, 0, 0));
            window.window_effects = Some(
                EffectsBuilder::new()
                    .effect(Effect::Sidebar)
                    .state(EffectState::FollowsWindowActiveState)
                    .build(),
            );
        }
        context
    };
    let builder = tauri::Builder::default();
    #[cfg(not(target_os = "macos"))]
    let builder = builder.plugin(tauri_plugin_notification::init());
    let app = builder
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updates::UpdateState::default())
        .manage(runtime::DesktopState::default())
        .setup(runtime::setup)
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            snapshot,
            desktop_version,
            check_for_updates,
            updates::download_update,
            updates::get_update_stop_snapshot,
            updates::install_update,
            local_changelog,
            open_external_url,
            save_settings,
            cancel_task,
            answer_approval,
            list_sessions,
            get_session,
            get_task,
            get_tasks,
            task_diff,
            session_worktree,
            cleanup_session_worktree,
            task_stream::task_stream_connected,
            history_usage,
            preview_history_cleanup,
            cleanup_history,
            scan_mcp_clients,
            discover_executables,
            discover_cli_models,
            cli_login,
            cli_account,
            cli_logout,
            install_mcp,
            check_mcp,
            runtime::take_service_startup,
            runtime::service::get_service_status,
            runtime::service::control_service,
            runtime::service::open_data_directory,
            runtime::service::open_service_log,
            runtime::set_desktop_locale,
            runtime::take_desktop_navigation,
            runtime::notifications::test_notification
        ])
        .build(context)
        .expect("Pivor desktop failed to start");
    let data_dir = default_data_dir();
    let _ = app_log::append(
        &data_dir,
        ServiceLogLevel::Info,
        "desktop/app",
        "Desktop app started",
        None,
    );
    #[cfg(target_os = "macos")]
    macos_notifications::setup(app.handle());
    task_stream::TaskStream::start(app.handle());
    service_log_stream::ServiceLogStream::start(app.handle());
    app.run(move |app, event| {
        if matches!(event, tauri::RunEvent::Exit) {
            app.state::<task_stream::TaskStream>().stop();
            app.state::<service_log_stream::ServiceLogStream>().stop();
            let _ = app_log::append(
                &data_dir,
                ServiceLogLevel::Info,
                "desktop/app",
                "Desktop app exited",
                None,
            );
        }
    });
}
