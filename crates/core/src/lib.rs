mod agents;
mod clis;
mod connections;
pub mod routes;
mod service;
mod sessions;
mod tasks;

pub use agents::*;
pub use clis::*;
pub use connections::*;
pub use service::*;
pub use sessions::*;
pub use tasks::*;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const SERVICE_COMPAT_VERSION: u32 = 5;
pub const MAX_INPUT_BYTES: usize = 64 * 1024;
pub const MAX_OUTPUT_BYTES: usize = 64 * 1024;
pub const MAX_LOG_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_EVENTS: usize = 200;
pub const MAX_CONCURRENT_TASKS: u32 = 16;
pub const MAX_ACTIVE_TASKS: u32 = 256;

#[derive(Debug, Clone, Serialize, Deserialize, thiserror::Error, JsonSchema, TS)]
#[error("{message}")]
pub struct ApiError {
    pub code: String,
    pub message: String,
}

impl ApiError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

pub fn typescript_bindings() -> String {
    [
        format!("const MAX_CONCURRENT_TASKS = {MAX_CONCURRENT_TASKS}"),
        format!("const MAX_ACTIVE_TASKS = {MAX_ACTIVE_TASKS}"),
        CliId::decl(),
        AgentId::decl(),
        PermissionMode::decl(),
        AgentConfig::decl(),
        ContextSummaryConfig::decl(),
        AgentStatus::decl(),
        AgentFallbackReason::decl(),
        PermissionSource::decl(),
        CodexSandboxSummary::decl(),
        AntigravitySandboxSummary::decl(),
        DeepseekSandboxSummary::decl(),
        PermissionContext::decl(),
        CodexSandboxConfig::decl(),
        AntigravitySandboxConfig::decl(),
        DeepseekSandboxConfig::decl(),
        CliConfig::decl(),
        Settings::decl(),
        CliAccountAuth::decl(),
        CliCapabilities::decl(),
        CliStatus::decl(),
        CliModelsRequest::decl(),
        DiscoverCliModelsRequest::decl(),
        CliLoginRequest::decl(),
        CliLoginResult::decl(),
        CliAccountRequest::decl(),
        CliModel::decl(),
        CliModelCatalog::decl(),
        ExecutableDiscoveryMode::decl(),
        DiscoverExecutablesRequest::decl(),
        DiscoverySource::decl(),
        ExecutableCandidate::decl(),
        ExecutableCandidates::decl(),
        McpCheckItemState::decl(),
        McpCheckItem::decl(),
        LocationSource::decl(),
        TargetReviewReason::decl(),
        McpLocations::decl(),
        McpClientStatus::decl(),
        McpDiagnostics::decl(),
        McpProtocolCheck::decl(),
        McpConnectionEvent::decl(),
        McpConnectionRecord::decl(),
        TaskVerification::decl(),
        DiagnoseMcpRequest::decl(),
        InstallMcpRequest::decl(),
        InstallMcpResult::decl(),
        TaskState::decl(),
        TaskKind::decl(),
        ContextSummaryStatus::decl(),
        ContextSummaryReason::decl(),
        ContextSummaryOrigin::decl(),
        QueueWaitReason::decl(),
        TaskStreamNotice::decl(),
        TaskStreamEvent::decl(),
        TaskDiffFile::decl(),
        TaskDiffSummary::decl(),
        SessionWorktreeStatus::decl(),
        CleanupWorktreeRequest::decl(),
        StartTaskRequest::decl(),
        HandoffWorkspace::decl(),
        HandoffHistoryScope::decl(),
        HandoffTaskRequest::decl(),
        TaskHandoff::decl(),
        ResumeTaskRequest::decl(),
        TaskEvent::decl(),
        ExecutionStep::decl(),
        ExecutionStepKind::decl(),
        ExecutionStepState::decl(),
        TaskFailureSource::decl(),
        TaskFailureCategory::decl(),
        TaskFailure::decl(),
        ApprovalKind::decl(),
        ApprovalDecision::decl(),
        ApprovalResponse::decl(),
        TaskApproval::decl(),
        OutputValidation::decl(),
        AnswerSpan::decl(),
        TaskRecord::decl(),
        ListSessionsRequest::decl(),
        GetSessionRequest::decl(),
        SessionSummary::decl(),
        SessionList::decl(),
        SessionTaskSummary::decl(),
        SessionDetail::decl(),
        TaskIdRequest::decl(),
        TaskStatusRequest::decl(),
        TaskResultRequest::decl(),
        TaskQuery::decl(),
        WaitTaskRequest::decl(),
        ServiceOrigin::decl(),
        Health::decl(),
        UpdateCheckResult::decl(),
        DownloadUpdateRequest::decl(),
        InstallUpdateRequest::decl(),
        UpdateInstallStage::decl(),
        UpdateInstallProgress::decl(),
        TaskActivitySummary::decl(),
        ServiceStatus::decl(),
        ServiceStart::decl(),
        StopServiceRequest::decl(),
        ServiceStopSnapshot::decl(),
        ServiceLogLevel::decl(),
        ServiceLogEntry::decl(),
        HistoryUsage::decl(),
        PreviewHistoryCleanupRequest::decl(),
        CleanupHistoryRequest::decl(),
        HistoryCleanupPreview::decl(),
        HistoryCleanupResult::decl(),
        ApiError::decl(),
    ]
    .into_iter()
    .map(|declaration| format!("export {}", declaration.trim_end_matches(';')))
    .collect::<Vec<_>>()
    .join("\n\n")
        + "\n"
}
