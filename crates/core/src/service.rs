use crate::{
    AgentId, CliId, QueueWaitReason, TaskFailureCategory, TaskKind, TaskRecord, TaskState,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ServiceOrigin {
    #[default]
    Unknown,
    Cli,
    Desktop,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct Health {
    #[serde(default)]
    pub origin: ServiceOrigin,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub mcp_command: Option<String>,
    pub api_version: u32,
    pub version: String,
    pub instance_id: String,
    pub active_tasks: u32,
    pub data_dir: String,
    #[serde(default)]
    pub started_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub configured: bool,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub notes: Option<String>,
    pub updater_available: bool,
    pub tag: Option<String>,
    pub published_at: Option<String>,
    pub release_url: Option<String>,
    pub download_url: Option<String>,
    pub sha256: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DownloadUpdateRequest {
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct InstallUpdateRequest {
    pub version: String,
    pub service: Option<StopServiceRequest>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum UpdateInstallStage {
    Checking,
    Downloading,
    Verifying,
    Ready,
    StoppingService,
    Installing,
    Restarting,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct UpdateInstallProgress {
    pub stage: UpdateInstallStage,
    #[ts(type = "number")]
    pub downloaded_bytes: u64,
    #[ts(type = "number | null")]
    pub total_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct TaskActivitySummary {
    pub id: String,
    #[serde(default)]
    pub kind: TaskKind,
    pub session_id: String,
    pub cli_id: CliId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub agent_id: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub agent_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<String>,
    #[serde(default)]
    pub is_resume: bool,
    pub state: TaskState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub queue_wait_reason: Option<QueueWaitReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub failure_category: Option<TaskFailureCategory>,
    #[serde(default)]
    pub stop_unconfirmed: bool,
    pub updated_at: String,
    pub prompt_preview: String,
}

impl From<TaskRecord> for TaskActivitySummary {
    fn from(task: TaskRecord) -> Self {
        Self::from(&task)
    }
}

impl From<&TaskRecord> for TaskActivitySummary {
    fn from(task: &TaskRecord) -> Self {
        Self {
            id: task.id.clone(),
            kind: task.kind,
            session_id: task.session_id.clone(),
            cli_id: task.cli_id,
            agent_id: task.agent_id.clone(),
            agent_name: task.agent_name.clone(),
            caller: task.caller.clone(),
            is_resume: task.parent_task_id.is_some(),
            state: task.state,
            queue_wait_reason: task.queue_wait_reason,
            failure_category: task.failure.as_ref().map(|failure| failure.category),
            stop_unconfirmed: false,
            updated_at: task.updated_at.clone(),
            prompt_preview: task
                .prompt
                .chars()
                .take(Self::PROMPT_PREVIEW_LENGTH)
                .collect(),
        }
    }
}

impl TaskActivitySummary {
    pub const PROMPT_PREVIEW_LENGTH: usize = 120;
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ServiceStatus {
    pub health: Health,
    pub recent_tasks: Vec<TaskActivitySummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "kind", content = "status", rename_all = "snake_case")]
pub enum ServiceStart {
    Started(ServiceStatus),
    Reused(ServiceStatus),
    VersionMismatch(ServiceStatus),
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct StopServiceRequest {
    pub instance_id: String,
    pub active_task_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ServiceStopSnapshot {
    pub instance_id: String,
    pub active_tasks: Vec<TaskActivitySummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ServiceLogLevel {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ServiceLogEntry {
    #[ts(type = "number")]
    pub id: u64,
    pub timestamp: String,
    pub level: ServiceLogLevel,
    pub target: String,
    pub message: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct HistoryUsage {
    pub task_count: u32,
    pub session_count: u32,
    #[ts(type = "number")]
    pub database_bytes: u64,
    #[ts(type = "number")]
    pub log_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct PreviewHistoryCleanupRequest {
    pub older_than_days: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CleanupHistoryRequest {
    pub before: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct HistoryCleanupPreview {
    pub before: String,
    pub task_count: u32,
    pub session_count: u32,
    #[serde(default)]
    pub skipped_worktree_sessions: u32,
    pub log_count: u32,
    #[ts(type = "number")]
    pub log_bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct HistoryCleanupResult {
    pub removed_tasks: u32,
    pub removed_sessions: u32,
    #[serde(default)]
    pub skipped_worktree_sessions: u32,
    pub removed_logs: u32,
    #[ts(type = "number")]
    pub freed_log_bytes: u64,
    pub failed_logs: u32,
    #[serde(default)]
    pub log_scan_failed: bool,
    pub database_compacted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Discovery {
    pub endpoint: String,
    pub token: String,
    #[serde(default)]
    pub mcp_token: String,
    pub instance_id: String,
    pub pid: u32,
    pub api_version: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_activity_accepts_legacy_summaries() {
        let activity: TaskActivitySummary = serde_json::from_value(serde_json::json!({
            "id": "task",
            "session_id": "session",
            "cli_id": "hermes",
            "state": "interrupted",
            "updated_at": "2026-01-01T00:00:00Z",
            "prompt_preview": "preview"
        }))
        .unwrap();
        assert_eq!(activity.kind, TaskKind::Standard);
        assert_eq!(activity.failure_category, None);
        assert_eq!(activity.agent_id, None);
        assert_eq!(activity.agent_name, None);
        assert!(!activity.stop_unconfirmed);
    }
}
