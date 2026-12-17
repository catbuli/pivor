use super::{ApiResult, body, query};
use crate::AppState;
use axum::{
    Json,
    extract::{Path as RoutePath, Query, State},
};
use pivor_core::*;

#[derive(serde::Deserialize)]
pub(super) struct TaskListQuery {
    #[serde(default)]
    active: bool,
    kind: Option<TaskKind>,
}

#[derive(serde::Deserialize)]
pub(super) struct TaskKindQuery {
    kind: Option<TaskKind>,
}

pub(super) async fn tasks(
    State(state): State<AppState>,
    payload: Result<Query<TaskListQuery>, axum::extract::rejection::QueryRejection>,
) -> ApiResult<Vec<TaskRecord>> {
    let filter = query(payload)?;
    let tasks = if filter.active {
        let mut tasks = state.manager.active_tasks().await;
        if let Some(kind) = filter.kind {
            tasks.retain(|task| task.kind == kind);
        }
        tasks
    } else {
        state.manager.tasks(filter.kind.unwrap_or_default()).await?
    };
    Ok(Json(tasks))
}
pub(super) async fn sessions(
    State(state): State<AppState>,
    payload: Result<Query<ListSessionsRequest>, axum::extract::rejection::QueryRejection>,
    scope: Result<Query<TaskKindQuery>, axum::extract::rejection::QueryRejection>,
) -> ApiResult<SessionList> {
    Ok(Json(
        state
            .manager
            .sessions(query(payload)?, query(scope)?.kind.unwrap_or_default())
            .await?,
    ))
}
pub(super) async fn session(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
    payload: Result<Query<SessionPageRequest>, axum::extract::rejection::QueryRejection>,
    scope: Result<Query<TaskKindQuery>, axum::extract::rejection::QueryRejection>,
) -> ApiResult<SessionDetail> {
    let page = query(payload)?;
    Ok(Json(
        state
            .manager
            .session(
                GetSessionRequest {
                    session_id: id,
                    cursor: page.cursor,
                    limit: page.limit,
                },
                query(scope)?.kind.unwrap_or_default(),
            )
            .await?,
    ))
}
pub(super) async fn session_worktree(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
) -> ApiResult<SessionWorktreeStatus> {
    Ok(Json(state.manager.session_worktree(id).await?))
}

pub(super) async fn cleanup_session_worktree(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
    payload: Result<Json<CleanupWorktreeRequest>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<()> {
    state
        .manager
        .cleanup_session_worktree(id, body(payload)?)
        .await?;
    Ok(Json(()))
}

pub(super) async fn task(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
    payload: Result<Query<TaskQuery>, axum::extract::rejection::QueryRejection>,
    scope: Result<Query<TaskKindQuery>, axum::extract::rejection::QueryRejection>,
) -> ApiResult<TaskRecord> {
    Ok(Json(
        state
            .manager
            .task_view(&id, query(payload)?, query(scope)?.kind)
            .await?,
    ))
}

pub(super) async fn task_diff(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
) -> ApiResult<TaskDiffSummary> {
    Ok(Json(state.manager.task_diff(&id).await?))
}

pub(super) async fn start_task(
    State(state): State<AppState>,
    payload: Result<Json<StartTaskRequest>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<TaskRecord> {
    Ok(Json(state.manager.start(body(payload)?).await?))
}
pub(super) async fn answer_approval(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
    payload: Result<Json<ApprovalResponse>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<()> {
    state.manager.answer_approval(&id, body(payload)?).await?;
    Ok(Json(()))
}

pub(super) async fn cancel_task(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
    scope: Result<Query<TaskKindQuery>, axum::extract::rejection::QueryRejection>,
) -> ApiResult<TaskRecord> {
    Ok(Json(state.manager.cancel(&id, query(scope)?.kind).await?))
}
pub(super) async fn resume_task(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
    payload: Result<Json<ResumeTaskRequest>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<TaskRecord> {
    let request = body(payload)?;
    if request.task_id != id {
        return Err(ApiError::new(
            "invalid_request",
            "The task ID in the path does not match the request",
        )
        .into());
    }
    Ok(Json(state.manager.resume(request).await?))
}
pub(super) async fn handoff_task(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
    payload: Result<Json<HandoffTaskRequest>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<TaskRecord> {
    let request = body(payload)?;
    if request.source_task_id != id {
        return Err(ApiError::new(
            "invalid_request",
            "The task ID in the path does not match source_task_id",
        )
        .into());
    }
    Ok(Json(state.manager.handoff(request).await?))
}
pub(super) async fn wait_task(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
    scope: Result<Query<TaskKindQuery>, axum::extract::rejection::QueryRejection>,
    payload: Result<Json<WaitTaskRequest>, axum::extract::rejection::JsonRejection>,
) -> ApiResult<TaskRecord> {
    let request = body(payload)?;
    Ok(Json(
        state
            .manager
            .wait(&id, request.timeout_secs.unwrap_or(50), query(scope)?.kind)
            .await?,
    ))
}
