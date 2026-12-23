use crate::{AgentFallbackReason, AgentId, CliId, PermissionMode};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    #[default]
    Standard,
    ContextSummary,
}

impl TaskKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::ContextSummary => "context_summary",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum ContextSummaryStatus {
    Pending,
    Summarized,
    Fallback,
    Skipped,
    Aborted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum ContextSummaryReason {
    Disabled,
    Unconfigured,
    BelowThreshold,
    UnsupportedCapability,
    CapacityUnavailable,
    Unavailable,
    ExecutionFailed,
    InvalidOutput,
    InsufficientReduction,
    Timeout,
    Cancelled,
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct ContextSummaryOrigin {
    pub source_task_id: String,
    pub target_task_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum QueueWaitReason {
    Capacity,
    DirectoryConflict,
    ContextSummary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Queued,
    Starting,
    Running,
    WaitingInput,
    Cancelling,
    Succeeded,
    Failed,
    Cancelled,
    Interrupted,
}

impl TaskState {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::Cancelled | Self::Interrupted
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TaskStreamNotice {
    Inactivity { cli_id: CliId, inactive_secs: u32 },
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct TaskStreamEvent {
    pub task_id: String,
    pub session_id: String,
    #[serde(default)]
    pub kind: TaskKind,
    pub state: TaskState,
    pub updated_at: String,
    pub sequence: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub summary_status: Option<ContextSummaryStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub queue_wait_reason: Option<QueueWaitReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub notice: Option<TaskStreamNotice>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct TaskDiffFile {
    pub path: String,
    pub status: String,
    pub additions: u32,
    pub deletions: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct TaskDiffSummary {
    pub available: bool,
    pub detail: Option<String>,
    pub branch: Option<String>,
    pub files: Vec<TaskDiffFile>,
    pub diff: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct SessionWorktreeStatus {
    pub exists: bool,
    pub branch: Option<String>,
    pub main_cwd: String,
    pub main_head: String,
    pub uncommitted_changes: bool,
    pub ahead_commits: Option<u32>,
    pub merge_command: Option<String>,
    pub merge_hint: Option<String>,
    pub cleanup_blocked: Option<String>,
    pub can_delete_branch: bool,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct CleanupWorktreeRequest {
    #[serde(default)]
    #[ts(optional)]
    pub force: Option<bool>,
    #[serde(default)]
    #[ts(optional)]
    pub delete_branch: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct StartTaskRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cli_id: Option<CliId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub agent_id: Option<AgentId>,
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<bool>,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<serde_json::Map<String, serde_json::Value>>")]
    #[ts(type = "Record<string, unknown> | null")]
    pub output_schema: Option<serde_json::Value>,
    pub idempotency_key: Option<String>,
    #[schemars(range(min = 1, max = 86400))]
    pub timeout_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<PermissionMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub caller: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum HandoffWorkspace {
    #[default]
    Source,
    Original,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum HandoffHistoryScope {
    #[default]
    Turn,
    Session,
    Chain,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct HandoffTaskRequest {
    pub source_task_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cli_id: Option<CliId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub agent_id: Option<AgentId>,
    pub prompt: String,
    #[ts(optional)]
    pub workspace: Option<HandoffWorkspace>,
    #[ts(optional)]
    pub include_prompt: Option<bool>,
    #[ts(optional)]
    pub include_output: Option<bool>,
    #[ts(optional)]
    pub include_changes: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub history_scope: Option<HandoffHistoryScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub include_steps: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub include_diff_stats: Option<bool>,
    #[ts(optional)]
    pub files: Option<Vec<String>>,
    #[schemars(with = "Option<serde_json::Map<String, serde_json::Value>>")]
    #[ts(optional, type = "Record<string, unknown>")]
    pub output_schema: Option<serde_json::Value>,
    #[ts(optional)]
    pub idempotency_key: Option<String>,
    #[ts(optional)]
    #[schemars(range(min = 1, max = 86400))]
    pub timeout_secs: Option<u32>,
    #[ts(optional)]
    pub model: Option<String>,
    #[ts(optional)]
    pub reasoning_effort: Option<String>,
    #[ts(optional)]
    pub permission: Option<PermissionMode>,
    #[schemars(skip)]
    #[ts(optional)]
    pub caller: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct TaskHandoff {
    pub source_task_id: String,
    pub source_session_id: String,
    pub source_cli_id: CliId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source_agent_id: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source_agent_name: Option<String>,
    pub workspace: HandoffWorkspace,
    pub include_prompt: bool,
    pub include_output: bool,
    pub include_changes: bool,
    #[serde(default)]
    pub history_scope: HandoffHistoryScope,
    #[serde(default)]
    pub include_steps: bool,
    #[serde(default)]
    pub include_diff_stats: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub worktree_owner_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub summary_task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub summary_status: Option<ContextSummaryStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub summary_reason: Option<ContextSummaryReason>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ResumeTaskRequest {
    pub task_id: String,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<serde_json::Map<String, serde_json::Value>>")]
    #[ts(type = "Record<string, unknown> | null")]
    pub output_schema: Option<serde_json::Value>,
    pub idempotency_key: Option<String>,
    #[schemars(range(min = 1, max = 86400))]
    pub timeout_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<PermissionMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub caller: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct TaskEvent {
    pub sequence: u32,
    pub kind: String,
    pub text: String,
    #[serde(default)]
    pub occurred_at: Option<String>,
    #[serde(default)]
    pub steps: Vec<ExecutionStep>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct ExecutionStep {
    pub id: Option<String>,
    pub title: String,
    pub state: ExecutionStepState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub kind: Option<ExecutionStepKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub exit_code: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionStepKind {
    Command,
    FileChange,
    FileRead,
    Search,
    McpTool,
    Tool,
    Message,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionStepState {
    Running,
    Completed,
    Failed,
    Information,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct TaskFailure {
    pub source: TaskFailureSource,
    pub category: TaskFailureCategory,
    pub message: String,
    pub http_status: Option<u16>,
    pub code: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum TaskFailureSource {
    Cli,
    Service,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum TaskFailureCategory {
    RateLimit,
    QuotaExceeded,
    Authentication,
    PermissionDenied,
    Network,
    ServiceUnavailable,
    Timeout,
    Process,
    Protocol,
    Interrupted,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum PermissionSource {
    Request,
    Agent,
    Settings,
    HandoffDefault,
    ResumeFallback,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct CodexSandboxSummary {
    pub network_access: bool,
    pub writable_root_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct AntigravitySandboxSummary {
    pub allowed_domain_count: u32,
    pub writable_root_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct DeepseekSandboxSummary {
    pub writable_root_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct PermissionContext {
    pub configured: PermissionMode,
    pub requested: Option<PermissionMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub agent_permission: Option<PermissionMode>,
    pub source: PermissionSource,
    pub settings_revision: u32,
    pub native_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub previous_permission: Option<PermissionMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub codex_sandbox: Option<CodexSandboxSummary>,
    #[serde(default)]
    pub auto_review: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub antigravity_sandbox: Option<AntigravitySandboxSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub deepseek_sandbox: Option<DeepseekSandboxSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalKind {
    Command,
    FileChange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    ApproveOnce,
    Deny,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ApprovalResponse {
    pub request_id: String,
    pub decision: ApprovalDecision,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct TaskApproval {
    pub request_id: String,
    pub kind: ApprovalKind,
    pub expires_at: String,
    pub detail: Option<String>,
    pub decision: Option<ApprovalDecision>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum OutputValidation {
    Valid,
    Invalid { path: String, reason: String },
    Missing,
    Truncated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct AnswerSpan {
    pub start: u32,
    pub end: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct TaskRecord {
    #[serde(default)]
    pub kind: TaskKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub summary_origin: Option<ContextSummaryOrigin>,
    #[serde(default)]
    pub interactive_approval: bool,
    #[serde(default)]
    pub approvals: Vec<TaskApproval>,
    pub id: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub parent_task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub handoff: Option<TaskHandoff>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub permission: Option<PermissionMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub permission_context: Option<PermissionContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub execution_cwd: Option<String>,
    pub cli_id: CliId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub agent_id: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub agent_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub agent_fallback_reason: Option<AgentFallbackReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<String>,
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_branch: Option<String>,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<String>>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub resolved_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub resolved_reasoning_effort: Option<String>,
    pub state: TaskState,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub finished_at: Option<String>,
    #[serde(default)]
    pub last_activity_at: Option<String>,
    #[serde(default)]
    pub queue_position: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub queue_wait_reason: Option<QueueWaitReason>,
    pub provider_session_id: Option<String>,
    pub output: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub answer_span: Option<AnswerSpan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub validation: Option<OutputValidation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(type = "number | null")]
    pub output_offset: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(type = "number | null")]
    pub output_total_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(type = "number | null")]
    pub output_next_offset: Option<u64>,
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub failure: Option<TaskFailure>,
    pub exit_code: Option<i32>,
    pub output_truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub output_source_truncated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub output_storage_shortfall: Option<bool>,
    pub events: Vec<TaskEvent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub dispatch_created: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_command: Option<String>,
}

impl TaskRecord {
    pub fn pending_approval(&self) -> Option<&TaskApproval> {
        if self.state != TaskState::WaitingInput {
            return None;
        }
        self.approvals
            .iter()
            .find(|a| a.detail.is_some() && a.decision.is_none())
    }

    pub fn clear_approval_details(&mut self) {
        for approval in &mut self.approvals {
            approval.detail = None;
        }
    }

    pub fn borrowed_worktree_owner(&self) -> Option<&str> {
        self.handoff.as_ref()?.worktree_owner_session_id.as_deref()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct TaskIdRequest {
    pub task_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, TS)]
pub struct TaskStatusRequest {
    pub task_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_sequence: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, TS)]
pub struct TaskResultRequest {
    pub task_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(type = "number | null")]
    pub offset: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema, TS)]
pub struct TaskQuery {
    #[serde(default)]
    pub after_sequence: Option<u32>,
    #[serde(default)]
    #[ts(type = "number | null")]
    pub offset: Option<u64>,
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct WaitTaskRequest {
    pub task_id: String,
    pub timeout_secs: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::BTreeSet;

    const TASK_STATES: &str = include_str!("../tests/fixtures/task-states.json");

    #[test]
    fn task_state_fixture_matches_the_complete_enum() {
        let rows: Vec<serde_json::Value> = serde_json::from_str(TASK_STATES).unwrap();
        let states: BTreeSet<_> = rows
            .iter()
            .map(|row| row["state"].as_str().unwrap())
            .collect();
        assert_eq!(states.len(), rows.len());
        let schema = serde_json::to_value(schemars::schema_for!(TaskState)).unwrap();
        let variants = schema["enum"].as_array().unwrap();
        let names: BTreeSet<_> = variants
            .iter()
            .map(|variant| variant.as_str().unwrap())
            .collect();
        assert_eq!(names.len(), variants.len());
        assert_eq!(states, names);
    }

    #[test]
    fn task_state_fixture_matches_terminal_classification() {
        #[derive(Deserialize)]
        struct Case {
            state: TaskState,
            terminal: bool,
        }
        for Case { state, terminal } in serde_json::from_str::<Vec<Case>>(TASK_STATES).unwrap() {
            assert_eq!(state.is_terminal(), terminal, "{state:?}");
        }
    }

    #[test]
    fn legacy_task_keeps_unknown_permissions_and_validation() {
        let task: TaskRecord =
            serde_json::from_str(include_str!("../tests/fixtures/legacy-task.json")).unwrap();
        assert_eq!(task.kind, TaskKind::Standard);
        assert!(!task.interactive_approval);
        assert!(task.approvals.is_empty());
        assert!(task.permission.is_none());
        assert!(task.permission_context.is_none());
        assert!(task.validation.is_none());
        assert!(task.agent_id.is_none());
        assert!(task.agent_name.is_none());
        assert!(task.agent_fallback_reason.is_none());
        assert!(task.summary_origin.is_none());
        assert!(task.resolved_model.is_none());
        assert!(task.resolved_reasoning_effort.is_none());
    }

    #[test]
    fn legacy_permission_context_preserves_codex_sandbox_summary() {
        let legacy = json!({
            "configured": "allow_edits",
            "requested": null,
            "source": "settings",
            "settings_revision": 1,
            "native_mode": "workspace-write",
            "codex_sandbox": {"network_access": true, "writable_root_count": 2}
        });
        let context: PermissionContext = serde_json::from_value(legacy).unwrap();
        assert!(!context.auto_review);
        assert!(context.antigravity_sandbox.is_none());
        assert!(context.deepseek_sandbox.is_none());
        assert_eq!(
            context.codex_sandbox,
            Some(CodexSandboxSummary {
                network_access: true,
                writable_root_count: 2,
            })
        );
    }

    #[test]
    fn task_targets_preserve_legacy_idempotency_and_reject_resume_switches() {
        let legacy_start = r#"{"cli_id":"codex","cwd":"/repo","prompt":"run","idempotency_key":"key","timeout_secs":null}"#;
        let start: StartTaskRequest = serde_json::from_str(legacy_start).unwrap();
        assert_eq!(serde_json::to_string(&start).unwrap(), legacy_start);
        let legacy_handoff = r#"{"source_task_id":"1","cli_id":"codex","prompt":"review","workspace":null,"include_prompt":null,"include_output":null,"include_changes":null,"files":null,"output_schema":null,"idempotency_key":"key","timeout_secs":null,"model":null,"reasoning_effort":null,"permission":null,"caller":null}"#;
        let handoff: HandoffTaskRequest = serde_json::from_str(legacy_handoff).unwrap();
        assert_eq!(serde_json::to_string(&handoff).unwrap(), legacy_handoff);
        for field in ["agent_id", "cli_id"] {
            let mut value = json!({"task_id":"1","prompt":"continue"});
            value[field] = json!("codex");
            assert!(serde_json::from_value::<ResumeTaskRequest>(value).is_err());
        }
    }

    #[test]
    fn legacy_event_steps_round_trip_without_optional_fields() {
        let legacy = json!({
            "sequence": 1,
            "kind": "item.completed",
            "text": "",
            "occurred_at": null,
            "steps": [{"id": "step-1", "title": "Run command: cargo check", "state": "completed"}]
        });
        let mut event: TaskEvent = serde_json::from_value(legacy.clone()).unwrap();
        let step = &event.steps[0];
        assert_eq!(step.kind, None);
        assert_eq!(step.detail, None);
        assert_eq!(step.exit_code, None);
        assert_eq!(
            serde_json::to_value(&event).unwrap()["steps"],
            legacy["steps"]
        );

        let step = &mut event.steps[0];
        step.kind = Some(ExecutionStepKind::Command);
        step.detail = Some("cargo check".into());
        step.exit_code = Some(0);
        let serialized = serde_json::to_value(&event).unwrap();
        assert_eq!(serialized["steps"][0]["kind"], "command");
        let event: TaskEvent = serde_json::from_value(serialized).unwrap();
        assert_eq!(event.steps[0].kind, Some(ExecutionStepKind::Command));
        assert_eq!(event.steps[0].detail.as_deref(), Some("cargo check"));
        assert_eq!(event.steps[0].exit_code, Some(0));
    }

    #[test]
    fn resolved_execution_settings_round_trip_with_legacy_task_records() {
        let legacy = json!({
            "id": "task",
            "cli_id": "codex",
            "cwd": "/workspace",
            "prompt": "run",
            "model": "requested",
            "reasoning_effort": "low",
            "state": "succeeded",
            "created_at": "2026-12-14T00:00:00Z",
            "updated_at": "2026-12-14T00:00:01Z",
            "output": "done",
            "output_truncated": false,
            "events": []
        });
        let mut record: TaskRecord = serde_json::from_value(legacy).unwrap();
        assert_eq!(record.kind, TaskKind::Standard);
        assert_eq!(record.summary_origin, None);
        assert_eq!(record.queue_wait_reason, None);
        assert_eq!(record.resolved_model, None);
        assert_eq!(record.resolved_reasoning_effort, None);
        let serialized = serde_json::to_value(&record).unwrap();
        assert!(serialized.get("resolved_model").is_none());
        assert!(serialized.get("resolved_reasoning_effort").is_none());
        record.resolved_model = Some("actual".into());
        record.resolved_reasoning_effort = Some("high".into());
        let serialized = serde_json::to_value(&record).unwrap();
        assert_eq!(serialized["resolved_model"], "actual");
        assert_eq!(serialized["resolved_reasoning_effort"], "high");
        let record: TaskRecord = serde_json::from_value(serialized).unwrap();
        assert_eq!(record.model.as_deref(), Some("requested"));
        assert_eq!(record.reasoning_effort.as_deref(), Some("low"));
        assert_eq!(record.resolved_model.as_deref(), Some("actual"));
        assert_eq!(record.resolved_reasoning_effort.as_deref(), Some("high"));
    }

    #[test]
    fn legacy_handoffs_omit_summary_fields_until_assigned() {
        let mut handoff: TaskHandoff = serde_json::from_value(json!({
            "source_task_id": "source", "source_session_id": "session", "source_cli_id": "codex",
            "workspace": "source", "include_prompt": true, "include_output": false,
            "include_changes": false
        }))
        .unwrap();
        assert_eq!(handoff.summary_task_id, None);
        assert_eq!(handoff.summary_status, None);
        assert_eq!(handoff.summary_reason, None);
        let legacy = serde_json::to_value(&handoff).unwrap();
        for field in ["summary_task_id", "summary_status", "summary_reason"] {
            assert!(legacy.get(field).is_none());
        }
        handoff.summary_task_id = Some("summary".into());
        handoff.summary_status = Some(ContextSummaryStatus::Fallback);
        handoff.summary_reason = Some(ContextSummaryReason::InvalidOutput);
        let stored = serde_json::to_value(&handoff).unwrap();
        assert_eq!(stored["summary_status"], "fallback");
        assert_eq!(stored["summary_reason"], "invalid_output");
        let restored: TaskHandoff = serde_json::from_value(stored).unwrap();
        assert_eq!(restored.summary_task_id, handoff.summary_task_id);
        assert_eq!(restored.summary_status, handoff.summary_status);
        assert_eq!(restored.summary_reason, handoff.summary_reason);
    }

    #[test]
    fn answer_span_round_trips_and_legacy_records_omit_it() {
        let mut record: TaskRecord = serde_json::from_value(json!({
            "id": "task", "cli_id": "codex", "cwd": "/workspace", "prompt": "run",
            "state": "succeeded", "created_at": "", "updated_at": "",
            "output": "检查\n完成", "output_truncated": false, "events": []
        }))
        .unwrap();
        assert_eq!(record.answer_span, None);
        assert!(
            serde_json::to_value(&record)
                .unwrap()
                .get("answer_span")
                .is_none()
        );
        let span = AnswerSpan { start: 7, end: 13 };
        record.answer_span = Some(span);
        let stored = serde_json::to_value(record).unwrap();
        assert_eq!(stored["answer_span"], json!({"start":7,"end":13}));
        let restored: TaskRecord = serde_json::from_value(stored).unwrap();
        assert_eq!(restored.answer_span, Some(span));
        assert_eq!(
            &restored.output[span.start as usize..span.end as usize],
            "完成"
        );
    }
}
