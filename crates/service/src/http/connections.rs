use super::{ApiResult, body};
use crate::{
    AppState, connections, diagnostics, internal, log_operation_failure,
    service_log::{self, record},
};
use axum::{
    Json,
    extract::{Query, State},
};
use pivor_core::*;

#[derive(serde::Deserialize)]
pub(super) struct ScanOptions {
    refresh: Option<bool>,
}

pub(super) async fn connections_scan(
    State(state): State<AppState>,
    Query(options): Query<ScanOptions>,
) -> ApiResult<Vec<McpClientStatus>> {
    scan_connections(state, options.refresh.unwrap_or(true))
        .await
        .map(Json)
        .map_err(|error| {
            log_operation_failure("service/mcp", "MCP client scan failed", &error);
            error.into()
        })
}

async fn scan_connections(
    state: AppState,
    refresh: bool,
) -> Result<Vec<McpClientStatus>, ApiError> {
    let settings = state.manager.settings().await?;
    let environment = state.manager.executable_environment(refresh).await;
    let mut clients = service_log::spawn_blocking(move || {
        Ok::<_, ApiError>(
            connections::Connections::new(state.data_dir, environment)?.scan(&settings),
        )
    })
    .await
    .map_err(internal)??;
    diagnostics::enrich(&state.store, &mut clients).await?;
    Ok(clients)
}
pub(super) async fn connections_install(
    State(state): State<AppState>,
    payload: Result<Json<InstallMcpRequest>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<InstallMcpResult> {
    let request = body(payload)?;
    install_connection(state, request)
        .await
        .map(Json)
        .map_err(|error| {
            log_operation_failure("service/mcp", "MCP installation did not complete", &error);
            error.into()
        })
}

async fn install_connection(
    state: AppState,
    request: InstallMcpRequest,
) -> Result<InstallMcpResult, ApiError> {
    let target_cli_id = request.target_cli_id;
    let guard = state.connection_lock.clone().lock_owned().await;
    let settings = state.manager.settings().await?;
    let environment = state.manager.executable_environment(false).await;
    let mut result = service_log::spawn_blocking(move || {
        let _guard = guard;
        connections::Connections::new(state.data_dir, environment)?.install(&settings, request)
    })
    .await
    .map_err(internal)??;
    diagnostics::enrich(&state.store, std::slice::from_mut(&mut result.client)).await?;
    record(
        ServiceLogLevel::Info,
        "service/mcp",
        "MCP installation complete",
        Some(format!(
            "{} | Configuration changed: {}",
            target_cli_id.display_name(),
            result.changed
        )),
    );
    Ok(result)
}
pub(super) async fn connections_check(
    State(state): State<AppState>,
    payload: Result<Json<DiagnoseMcpRequest>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<McpClientStatus> {
    let request = body(payload)?;
    check_connection(state, request)
        .await
        .map(Json)
        .map_err(|error| {
            log_operation_failure("service/mcp", "MCP diagnostics did not complete", &error);
            error.into()
        })
}

async fn check_connection(
    state: AppState,
    request: DiagnoseMcpRequest,
) -> Result<McpClientStatus, ApiError> {
    let target_cli_id = request.target_cli_id;
    let _guard = state.connection_lock.lock().await;
    let settings = state.manager.settings().await?;
    let environment = state.manager.executable_environment(false).await;
    let client =
        diagnostics::check(&state.store, state.data_dir, settings, request, environment).await?;
    let passed = client
        .diagnostics
        .protocol
        .as_ref()
        .is_some_and(|check| check.passed);
    let (level, message) = if passed {
        (ServiceLogLevel::Info, "MCP protocol check passed")
    } else {
        (ServiceLogLevel::Warn, "MCP protocol check failed")
    };
    record(
        level,
        "service/mcp",
        message,
        Some(target_cli_id.display_name().into()),
    );
    Ok(client)
}

pub(super) async fn connections_history(
    State(state): State<AppState>,
) -> ApiResult<Vec<McpConnectionRecord>> {
    Ok(Json(state.store.connection_history().await?))
}
pub(super) async fn connections_record(
    State(state): State<AppState>,
    payload: Result<Json<McpConnectionEvent>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<serde_json::Value> {
    diagnostics::record_connection(&state.store, body(payload)?).await?;
    Ok(Json(serde_json::json!({"recorded": true})))
}
