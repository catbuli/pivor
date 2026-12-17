use crate::TaskKind;
use serde::{Deserialize, Serialize};

pub const API_PREFIX: &str = "/api/v1";

pub const HEALTH: &str = "/health";
pub const SERVICE: &str = "/service";
pub const SERVICE_STOP: &str = "/service/stop";
pub const LOGS_STREAM: &str = "/logs/stream";
pub const SETTINGS: &str = "/settings";
pub const HISTORY: &str = "/history";
pub const HISTORY_PREVIEW: &str = "/history/preview";
pub const HISTORY_CLEANUP: &str = "/history/cleanup";

pub const CLIS: &str = "/clis";
pub const AGENTS: &str = "/agents";
pub const CLI_EXECUTABLES: &str = "/clis/executables";
pub const CLI_MODELS: &str = "/clis/models";
pub const CLI_LOGIN: &str = "/clis/login";
pub const CLI_ACCOUNT: &str = "/clis/account";
pub const CLI_LOGOUT: &str = "/clis/logout";
pub const CONNECTIONS: &str = "/connections";
pub const CONNECTIONS_INSTALL: &str = "/connections/install";
pub const CONNECTIONS_CHECK: &str = "/connections/check";
pub const CONNECTIONS_HISTORY: &str = "/connections/history";
pub const CONNECTIONS_RECORD: &str = "/connections/record";

pub const SESSIONS: &str = "/sessions";
pub const SESSION: &str = "/sessions/{id}";
pub const SESSION_WORKTREE: &str = "/sessions/{id}/worktree";
pub const SESSION_WORKTREE_CLEANUP: &str = "/sessions/{id}/worktree/cleanup";

pub const TASKS: &str = "/tasks";
pub const TASKS_STREAM: &str = "/tasks/stream";
pub const TASK: &str = "/tasks/{id}";
pub const TASK_DIFF: &str = "/tasks/{id}/diff";
pub const TASK_CANCEL: &str = "/tasks/{id}/cancel";
pub const TASK_APPROVAL: &str = "/tasks/{id}/approval";
pub const TASK_WAIT: &str = "/tasks/{id}/wait";
pub const TASK_RESUME: &str = "/tasks/{id}/resume";
pub const TASK_HANDOFF: &str = "/tasks/{id}/handoff";

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct TaskListQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<TaskKind>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct TaskKindQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<TaskKind>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct ConnectionsQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<bool>,
}
