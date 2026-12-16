use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, MatchedPath, Query, Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};

use crate::{
    AppState, diff, log_operation_failure, mcp,
    service_log::{self, record},
    task_stream,
};
use pivor_core::*;

use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};

mod connections;
mod tasks;

use connections::*;
use tasks::*;

pub(super) struct HttpError(ApiError);
#[derive(Clone)]
struct HttpErrorCode(String);
impl From<ApiError> for HttpError {
    fn from(error: ApiError) -> Self {
        Self(error)
    }
}
impl IntoResponse for HttpError {
    fn into_response(self) -> Response {
        let status = match self.0.code.as_str() {
            "task_not_found" | "session_not_found" | "worktree_not_found" | "agent_not_found" => {
                StatusCode::NOT_FOUND
            }
            "workspace_denied"
            | "permission_escalation_denied"
            | "worktree_not_owner"
            | "unsupported_task_kind" => StatusCode::FORBIDDEN,
            "idempotency_conflict"
            | "approval_closed"
            | "config_changed"
            | "mcp_target_confirmation_required"
            | "settings_changed"
            | "worktree_changed"
            | "mcp_conflict"
            | "session_busy"
            | "agent_disabled"
            | "cli_login_busy"
            | "session_advanced"
            | "instance_mismatch"
            | "service_tasks_changed"
            | "worktree_dirty"
            | "worktree_unmerged"
            | "task_history_removed" => StatusCode::CONFLICT,
            "queue_full" => StatusCode::TOO_MANY_REQUESTS,
            "storage_error" | "internal_error" => StatusCode::INTERNAL_SERVER_ERROR,
            "service_stopping" => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::BAD_REQUEST,
        };
        let code = HttpErrorCode(self.0.code.clone());
        (status, axum::Extension(code), Json(self.0)).into_response()
    }
}
pub(super) type ApiResult<T> = Result<Json<T>, HttpError>;

fn query<T>(
    payload: Result<Query<T>, axum::extract::rejection::QueryRejection>,
) -> Result<T, HttpError> {
    payload.map(|Query(value)| value).map_err(|_| {
        HttpError(ApiError::new(
            "invalid_request",
            "Invalid query format or field types",
        ))
    })
}

fn body<T>(
    payload: Result<Json<T>, axum::extract::rejection::JsonRejection>,
) -> Result<T, HttpError> {
    payload.map(|Json(value)| value).map_err(|_| {
        HttpError(ApiError::new(
            "invalid_request",
            "Invalid JSON request format or field types",
        ))
    })
}

pub(super) fn router(state: AppState) -> Router {
    let mcp = StreamableHttpService::new(
        mcp::PivorMcp::http_factory(state.manager.clone()),
        LocalSessionManager::default().into(),
        StreamableHttpServerConfig::default().with_cancellation_token(state.stop.child_token()),
    );
    Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/service", get(service_status))
        .route("/api/v1/service/stop", post(stop_service))
        .route("/api/v1/logs/stream", get(service_log::subscribe))
        .route("/api/v1/settings", get(settings).put(save_settings))
        .route("/api/v1/history", get(history_usage))
        .route("/api/v1/history/preview", post(preview_history_cleanup))
        .route("/api/v1/history/cleanup", post(cleanup_history))
        .route("/api/v1/clis", get(clis_list))
        .route("/api/v1/agents", get(agents_list))
        .route("/api/v1/clis/executables", post(discover_executables))
        .route("/api/v1/clis/models", post(discover_cli_models))
        .route("/api/v1/clis/login", post(cli_login))
        .route("/api/v1/clis/account", post(cli_account))
        .route("/api/v1/clis/logout", post(cli_logout))
        .route("/api/v1/connections", get(connections_scan))
        .route("/api/v1/connections/install", post(connections_install))
        .route("/api/v1/connections/check", post(connections_check))
        .route("/api/v1/connections/history", get(connections_history))
        .route("/api/v1/connections/record", post(connections_record))
        .route("/api/v1/sessions", get(sessions))
        .route("/api/v1/sessions/{id}", get(session))
        .route("/api/v1/sessions/{id}/worktree", get(session_worktree))
        .route(
            "/api/v1/sessions/{id}/worktree/cleanup",
            post(cleanup_session_worktree),
        )
        .route("/api/v1/tasks", get(tasks).post(start_task))
        .route("/api/v1/tasks/stream", get(task_stream::subscribe))
        .route("/api/v1/tasks/{id}", get(task))
        .route("/api/v1/tasks/{id}/diff", get(diff::task_diff))
        .route("/api/v1/tasks/{id}/cancel", post(cancel_task))
        .route("/api/v1/tasks/{id}/approval", post(answer_approval))
        .route("/api/v1/tasks/{id}/wait", post(wait_task))
        .route("/api/v1/tasks/{id}/resume", post(resume_task))
        .route("/api/v1/tasks/{id}/handoff", post(handoff_task))
        .route_service("/mcp", mcp)
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .layer(middleware::from_fn_with_state(state.clone(), authenticate))
        .with_state(state)
}

async fn authenticate(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let method = match request.method().as_str() {
        method @ ("GET" | "HEAD" | "POST" | "PUT" | "DELETE" | "PATCH" | "OPTIONS" | "TRACE"
        | "CONNECT") => method.to_owned(),
        _ => "OTHER".into(),
    };
    let route = request.extensions().get::<MatchedPath>().cloned();
    let token = if route.as_ref().is_some_and(|path| path.as_str() == "/mcp") {
        &state.discovery.mcp_token
    } else {
        &state.discovery.token
    };
    let expected = format!("Bearer {token}");
    let authenticated = !token.is_empty()
        && request
            .headers()
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            == Some(expected.as_str());
    service_log::CURRENT
        .scope(state.log, async move {
            let response = if !authenticated {
                http_rejection(
                    StatusCode::UNAUTHORIZED,
                    "unauthorized",
                    "Local service credentials are required",
                )
            } else if request.headers().contains_key("origin") {
                http_rejection(
                    StatusCode::FORBIDDEN,
                    "origin_denied",
                    "Connect using a local client",
                )
            } else {
                next.run(request).await
            };
            let status = response.status();
            if status.is_client_error() || status.is_server_error() {
                let path = route
                    .as_ref()
                    .map_or("Unmatched route", MatchedPath::as_str);
                let code = response
                    .extensions()
                    .get::<HttpErrorCode>()
                    .map(|code| code.0.as_str());
                let (level, summary, fallback) = match status {
                    StatusCode::UNAUTHORIZED => (
                        ServiceLogLevel::Warn,
                        "HTTP authentication failed",
                        "unauthorized",
                    ),
                    StatusCode::FORBIDDEN => {
                        (ServiceLogLevel::Warn, "HTTP request denied", "forbidden")
                    }
                    StatusCode::NOT_FOUND => (
                        ServiceLogLevel::Warn,
                        "HTTP resource not found",
                        "not_found",
                    ),
                    StatusCode::METHOD_NOT_ALLOWED => (
                        ServiceLogLevel::Warn,
                        "HTTP method not supported",
                        "method_not_allowed",
                    ),
                    status if status.is_server_error() => (
                        ServiceLogLevel::Error,
                        "HTTP request failed",
                        "http_server_error",
                    ),
                    _ => (
                        ServiceLogLevel::Warn,
                        "HTTP request did not complete",
                        "http_client_error",
                    ),
                };
                record(
                    level,
                    "service/http",
                    summary,
                    Some(format!(
                        "{method} {path} {} | {}",
                        status.as_u16(),
                        code.unwrap_or(fallback)
                    )),
                );
            }
            response
        })
        .await
}

fn http_rejection(status: StatusCode, code: &str, message: &'static str) -> Response {
    (
        status,
        axum::Extension(HttpErrorCode(code.into())),
        Json(ApiError::new(code, message)),
    )
        .into_response()
}
async fn health(State(state): State<AppState>) -> Json<Health> {
    Json(Health {
        origin: state.manager.origin(),
        mcp_command: std::env::current_exe()
            .ok()
            .map(|path| path.to_string_lossy().into_owned()),
        api_version: SERVICE_COMPAT_VERSION,
        version: env!("CARGO_PKG_VERSION").into(),
        instance_id: state.discovery.instance_id.clone(),
        active_tasks: state.manager.active_count().await,
        data_dir: state.data_dir.to_string_lossy().into_owned(),
        started_at: Some(state.started_at.clone()),
    })
}
async fn service_status(State(state): State<AppState>) -> ApiResult<ServiceStatus> {
    let recent_tasks = state.manager.task_activity(TaskKind::Standard).await?;
    let health = health(State(state)).await.0;
    Ok(Json(ServiceStatus {
        health,
        recent_tasks,
    }))
}
async fn stop_service(
    State(state): State<AppState>,
    payload: Result<Json<StopServiceRequest>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<serde_json::Value> {
    let request = body(payload)?;
    if request.instance_id != state.discovery.instance_id {
        return Err(ApiError::new(
            "instance_mismatch",
            "The service instance has changed. Review and confirm again",
        )
        .into());
    }
    state
        .manager
        .prepare_shutdown(request.active_task_ids)
        .await?;
    state.stop.cancel();
    Ok(Json(serde_json::json!({"stopping": true})))
}
async fn settings(State(state): State<AppState>) -> ApiResult<Settings> {
    Ok(Json(state.manager.settings().await?))
}
async fn save_settings(
    State(state): State<AppState>,
    payload: Result<Json<Settings>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<Settings> {
    let settings = body(payload).inspect_err(|error| {
        log_operation_failure(
            "service/settings",
            "Service settings validation failed",
            &error.0,
        );
    })?;
    Ok(Json(state.manager.save_settings(settings).await?))
}
async fn history_usage(State(state): State<AppState>) -> ApiResult<HistoryUsage> {
    Ok(Json(state.manager.history_usage().await?))
}
async fn preview_history_cleanup(
    State(state): State<AppState>,
    payload: Result<Json<PreviewHistoryCleanupRequest>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<HistoryCleanupPreview> {
    Ok(Json(
        state
            .manager
            .preview_history_cleanup(body(payload)?)
            .await?,
    ))
}
async fn cleanup_history(
    State(state): State<AppState>,
    payload: Result<Json<CleanupHistoryRequest>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<HistoryCleanupResult> {
    Ok(Json(state.manager.cleanup_history(body(payload)?).await?))
}
async fn clis_list(State(state): State<AppState>) -> ApiResult<Vec<CliStatus>> {
    Ok(Json(state.manager.clis().await?))
}

async fn agents_list(State(state): State<AppState>) -> ApiResult<Vec<AgentStatus>> {
    Ok(Json(state.manager.agents().await?))
}
async fn cli_login(
    State(state): State<AppState>,
    payload: Result<Json<CliLoginRequest>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<CliLoginResult> {
    Ok(Json(state.manager.cli_login(body(payload)?).await?))
}

async fn cli_account(
    State(state): State<AppState>,
    payload: Result<Json<CliAccountRequest>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<Option<&'static str>> {
    Ok(Json(state.manager.cli_account(body(payload)?).await?))
}

async fn cli_logout(
    State(state): State<AppState>,
    payload: Result<Json<CliAccountRequest>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<()> {
    Ok(Json(state.manager.cli_logout(body(payload)?).await?))
}
async fn discover_executables(
    State(state): State<AppState>,
    payload: Result<Json<DiscoverExecutablesRequest>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<ExecutableCandidates> {
    Ok(Json(
        state.manager.discover_executables(body(payload)?).await?,
    ))
}
async fn discover_cli_models(
    State(state): State<AppState>,
    payload: Result<Json<DiscoverCliModelsRequest>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<CliModelCatalog> {
    Ok(Json(
        state.manager.discover_cli_models(body(payload)?).await?,
    ))
}
