use super::{ApiResult, body};
use crate::AppState;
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
    Ok(Json(
        state
            .manager
            .scan_connections(options.refresh.unwrap_or(true))
            .await?,
    ))
}

pub(super) async fn connections_install(
    State(state): State<AppState>,
    payload: Result<Json<InstallMcpRequest>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<InstallMcpResult> {
    Ok(Json(
        state.manager.install_connection(body(payload)?).await?,
    ))
}

pub(super) async fn connections_check(
    State(state): State<AppState>,
    payload: Result<Json<DiagnoseMcpRequest>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<McpClientStatus> {
    Ok(Json(state.manager.check_connection(body(payload)?).await?))
}

pub(super) async fn connections_history(
    State(state): State<AppState>,
) -> ApiResult<Vec<McpConnectionRecord>> {
    Ok(Json(state.manager.connection_history().await?))
}

pub(super) async fn connections_record(
    State(state): State<AppState>,
    payload: Result<Json<McpConnectionEvent>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<serde_json::Value> {
    state.manager.record_connection(body(payload)?).await?;
    Ok(Json(serde_json::json!({"recorded": true})))
}
