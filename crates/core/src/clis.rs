use crate::{AgentConfig, ContextSummaryConfig};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

fn default_concurrency() -> u32 {
    4
}

fn default_active_task_limit() -> u32 {
    32
}

fn default_task_inactivity_timeout_secs() -> Option<u32> {
    Some(1800)
}

fn default_task_inactivity_warning_secs() -> Option<u32> {
    Some(300)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum CliId {
    Codex,
    Antigravity,
    Zcode,
    Deepseek,
    Hermes,
    Claude,
}

impl CliId {
    pub const ALL: [Self; 6] = [
        Self::Codex,
        Self::Antigravity,
        Self::Zcode,
        Self::Deepseek,
        Self::Hermes,
        Self::Claude,
    ];

    pub fn executable(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Antigravity => "agy",
            Self::Zcode => "zcode",
            Self::Deepseek => "dsh",
            Self::Hermes => "hermes",
            Self::Claude => "claude",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity",
            Self::Zcode => "ZCode",
            Self::Deepseek => "DeepSeek Harness",
            Self::Hermes => "Hermes Agent",
            Self::Claude => "Claude Code",
        }
    }

    pub fn display_name_with_agent(self, agent_name: Option<&str>) -> String {
        let cli_name = self.display_name();
        match agent_name {
            Some(name) => format!("{name} · {cli_name}"),
            None => cli_name.to_owned(),
        }
    }

    pub fn supports_auto_review(self) -> bool {
        matches!(self, Self::Codex | Self::Antigravity | Self::Deepseek)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS, Default)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    #[default]
    ReadOnly,
    AllowEdits,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct CliConfig {
    pub id: CliId,
    pub enabled: bool,
    pub executable: String,
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    pub permission: PermissionMode,
    #[serde(default)]
    pub interactive_approval: bool,
    #[serde(default)]
    pub auto_review: bool,
    #[serde(default)]
    pub codex_sandbox: CodexSandboxConfig,
    #[serde(default)]
    pub antigravity_sandbox: AntigravitySandboxConfig,
    #[serde(default)]
    pub deepseek_sandbox: DeepseekSandboxConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(default)]
pub struct CodexSandboxConfig {
    pub network_access: bool,
    pub writable_roots: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(default)]
pub struct AntigravitySandboxConfig {
    pub allowed_domains: Vec<String>,
    pub writable_roots: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(default)]
pub struct DeepseekSandboxConfig {
    pub writable_roots: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct Settings {
    #[serde(default)]
    pub revision: u32,
    pub clis: Vec<CliConfig>,
    pub agents: Vec<AgentConfig>,
    #[serde(default)]
    pub context_summary: ContextSummaryConfig,
    #[serde(default = "default_concurrency")]
    pub max_concurrent_tasks: u32,
    #[serde(default = "default_active_task_limit")]
    pub max_active_tasks: u32,
    #[serde(default = "default_task_inactivity_timeout_secs")]
    pub task_inactivity_timeout_secs: Option<u32>,
    #[serde(default = "default_task_inactivity_warning_secs")]
    pub task_inactivity_warning_secs: Option<u32>,
    #[serde(default)]
    pub allow_concurrent_directory_writes: bool,
    #[serde(default)]
    pub history_retention_days: Option<u32>,
    #[serde(default)]
    pub notifications_enabled: bool,
    #[serde(default)]
    pub restrict_workspaces: bool,
    #[serde(default)]
    pub default_worktree: bool,
    pub workspaces: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            revision: 0,
            clis: CliId::ALL
                .into_iter()
                .map(|id| CliConfig {
                    id,
                    enabled: id != CliId::Hermes,
                    executable: id.executable().into(),
                    model: None,
                    reasoning_effort: None,
                    permission: if id == CliId::Hermes {
                        PermissionMode::AllowEdits
                    } else {
                        PermissionMode::ReadOnly
                    },
                    interactive_approval: false,
                    auto_review: false,
                    codex_sandbox: CodexSandboxConfig::default(),
                    antigravity_sandbox: AntigravitySandboxConfig::default(),
                    deepseek_sandbox: DeepseekSandboxConfig::default(),
                })
                .collect(),
            agents: Vec::new(),
            context_summary: ContextSummaryConfig::default(),
            restrict_workspaces: false,
            max_concurrent_tasks: default_concurrency(),
            max_active_tasks: default_active_task_limit(),
            task_inactivity_timeout_secs: default_task_inactivity_timeout_secs(),
            task_inactivity_warning_secs: default_task_inactivity_warning_secs(),
            allow_concurrent_directory_writes: false,
            history_retention_days: None,
            notifications_enabled: false,
            workspaces: Vec::new(),
            default_worktree: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum CliAccountAuth {
    ZcodeCodingPlan,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct CliCapabilities {
    #[serde(default)]
    #[ts(optional = nullable)]
    pub account_auth: Option<CliAccountAuth>,
    pub structured_output: bool,
    #[serde(default)]
    pub output_schema: bool,
    pub cancellation: bool,
    pub resume: bool,
    pub interactive_approval: bool,
    #[serde(default)]
    pub auto_review: bool,
    pub model_override: bool,
    pub reasoning_override: bool,
    pub reasoning_efforts: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct CliModelsRequest {
    pub cli_id: CliId,
    #[serde(default)]
    pub refresh: bool,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub model: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DiscoverCliModelsRequest {
    pub cli_id: CliId,
    pub executable: String,
    #[serde(default)]
    pub refresh: bool,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub model: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CliLoginRequest {
    pub cli_id: CliId,
    pub resolved_path: String,
    pub provider: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CliLoginResult {
    pub model: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CliAccountRequest {
    pub cli_id: CliId,
    pub resolved_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct CliModel {
    pub id: String,
    pub name: String,
    pub reasoning_efforts: Vec<String>,
    pub default_reasoning_effort: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reasoning_efforts_known: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct CliModelCatalog {
    pub cli_id: CliId,
    pub models: Vec<CliModel>,
    pub default_model: Option<String>,
    pub reasoning_efforts: Vec<String>,
    pub model_override: bool,
    pub reasoning_override: bool,
    pub model_list_supported: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct CliStatus {
    pub config: CliConfig,
    pub available: bool,
    #[serde(default)]
    pub startup_checking: bool,
    #[serde(default)]
    pub startup_verified: bool,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub startup_timeout_secs: Option<u32>,
    pub resolved_path: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub bundled_app: Option<String>,
    pub detail: String,
    pub capabilities: CliCapabilities,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ExecutableDiscoveryMode {
    #[default]
    Full,
    List,
    Check,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DiscoverExecutablesRequest {
    pub cli_id: CliId,
    pub executable: String,
    #[serde(default)]
    pub mode: ExecutableDiscoveryMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum DiscoverySource {
    ExplicitPath,
    ShellPath,
    ServicePath,
    CommonDir,
    Platform,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ExecutableCandidate {
    pub path: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub discovered_via: Option<DiscoverySource>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub bundled_app: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub version: Option<String>,
    #[serde(default)]
    pub startup_checking: bool,
    pub startup_verified: bool,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub startup_timeout_secs: Option<u32>,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ExecutableCandidates {
    pub resolved_path: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub preferred_path: Option<String>,
    pub candidates: Vec<ExecutableCandidate>,
    pub truncated: bool,
}

#[cfg(test)]
mod tests;
