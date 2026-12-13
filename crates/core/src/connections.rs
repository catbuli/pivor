use crate::{CliId, TaskState};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct McpCheckItem {
    pub id: String,
    pub label: String,
    pub state: McpCheckItemState,
    pub path: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum McpCheckItemState {
    Ready,
    Outdated,
    Conflict,
    Missing,
    Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LocationSource {
    ServiceEnv,
    LoginShell,
    Default,
    Isolated,
    Native,
    Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TargetReviewReason {
    DifferentRoots,
    CustomUnverified,
}

#[derive(Debug, Clone, Hash, Serialize, Deserialize, TS)]
pub struct McpLocations {
    pub execution_root: Option<String>,
    pub execution_source: LocationSource,
    pub target_source: LocationSource,
    pub review_reason: Option<TargetReviewReason>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct McpClientStatus {
    pub id: CliId,
    pub detected: bool,
    pub executable: Option<String>,
    pub config_path: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub mcp_command: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub other_mcp_command: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub locations: Option<McpLocations>,
    pub revision: String,
    pub state: String,
    pub detail: String,
    #[serde(default)]
    pub items: Vec<McpCheckItem>,
    pub tracks_client: bool,
    pub config_key: Option<String>,
    pub diagnostics: McpDiagnostics,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
pub struct McpDiagnostics {
    pub protocol: Option<McpProtocolCheck>,
    pub connection: Option<McpConnectionRecord>,
    pub task: Option<TaskVerification>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct McpProtocolCheck {
    pub checked_at: String,
    pub passed: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct McpConnectionEvent {
    pub client_id: Option<CliId>,
    pub client_name: String,
    pub client_version: String,
    pub transport: String,
    pub config_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct McpConnectionRecord {
    pub event: McpConnectionEvent,
    pub connected_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct TaskVerification {
    pub task_id: String,
    pub state: TaskState,
    pub finished_at: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DiagnoseMcpRequest {
    pub target_cli_id: CliId,
    pub expected_revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct InstallMcpRequest {
    pub target_cli_id: CliId,
    pub expected_revision: String,
    #[serde(default)]
    pub replace: bool,
    #[serde(default)]
    pub confirm_target: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct InstallMcpResult {
    pub client: McpClientStatus,
    pub changed: bool,
    pub backup_path: Option<String>,
}
