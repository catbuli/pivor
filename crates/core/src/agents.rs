use crate::{CliId, PermissionMode};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, TS)]
#[serde(transparent)]
pub struct AgentId(pub String);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(default, deny_unknown_fields)]
pub struct ContextSummaryConfig {
    pub enabled: bool,
    pub cli_id: Option<CliId>,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct AgentConfig {
    pub id: AgentId,
    pub name: String,
    pub description: Option<String>,
    pub cli_id: CliId,
    pub enabled: bool,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub permission: Option<PermissionMode>,
    pub worktree: Option<bool>,
    pub instructions: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
pub struct AgentStatus {
    pub agent_id: AgentId,
    pub name: String,
    pub description: Option<String>,
    pub cli_id: CliId,
    pub available: bool,
    pub unavailable_reason: Option<String>,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub permission: PermissionMode,
    pub permission_limit: PermissionMode,
    pub worktree: Option<bool>,
    pub has_instructions: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum AgentFallbackReason {
    Disabled,
    Deleted,
    CliChanged,
}
