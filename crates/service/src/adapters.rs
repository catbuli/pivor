mod antigravity;
mod claude;
mod codex;
pub(crate) use codex::RolloutLookup;
pub(crate) mod deepseek;
mod hermes;
pub(crate) mod interaction;
mod output;
pub(crate) use output::ParsedOutput;
mod zcode;
pub(crate) use zcode::zcode_logged_settings;

#[cfg(test)]
mod tests;

use crate::{
    executables::ExecutableEnvironment, files::RuntimeFileKind, process::model_query::query_timeout,
};
use pivor_core::{
    ApiError, CliAccountAuth, CliConfig, CliId, CliLoginResult, CliModelCatalog, ExecutionStep,
    ExecutionStepKind, ExecutionStepState, McpCheckItem, McpCheckItemState, OutputValidation,
    PermissionMode, StartTaskRequest, TaskEvent, TaskFailureCategory, TaskRecord, TaskState,
};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    process::Output,
};
use tokio::process::Command;

const MAX_STEP_TITLE_BYTES: usize = 160;
const MAX_STEP_DETAIL_BYTES: usize = 240;

pub(crate) enum CliLoginMethod {
    Zcode(zcode::bundled::LoginProvider),
}

#[derive(Debug)]
pub(crate) enum CliLoginError {
    Failed,
    TimedOut,
    InvalidResponse,
    ModelUpdateFailed,
}

pub(crate) fn login_method(
    auth: CliAccountAuth,
    provider: Option<&str>,
) -> Result<CliLoginMethod, ApiError> {
    match auth {
        CliAccountAuth::ZcodeCodingPlan => {
            zcode::bundled::LoginProvider::parse(provider).map(CliLoginMethod::Zcode)
        }
    }
}

impl CliLoginMethod {
    pub(crate) fn configure(&self, command: &mut Command) {
        match self {
            Self::Zcode(provider) => provider.configure_login(command),
        }
    }

    pub(crate) fn result(&self, output: &Output) -> Result<CliLoginResult, CliLoginError> {
        match self {
            Self::Zcode(provider) => provider.login_result(output),
        }
    }
}

#[derive(Clone)]
pub struct PluginFile {
    pub id: &'static str,
    pub label: &'static str,
    pub path: PathBuf,
    pub contents: Vec<u8>,
    pub backup_on_replace: bool,
}

impl PluginFile {
    fn delegation_skill(
        path: PathBuf,
        template: &str,
        version: &str,
        backup_on_replace: bool,
    ) -> Self {
        Self {
            id: "plugin_skill",
            label: "Delegation skill",
            path,
            contents: template.replace("{{SKILL_VERSION}}", version).into_bytes(),
            backup_on_replace,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum DirectoryRule {
    Profile(&'static str, &'static str),
    Managed(&'static str, &'static str),
    Native(Option<&'static str>),
}

impl DirectoryRule {
    pub fn variable(self) -> Option<&'static str> {
        match self {
            Self::Profile(name, _) | Self::Managed(name, _) => Some(name),
            Self::Native(name) => name,
        }
    }
}

pub(crate) fn directory_rule(id: CliId) -> DirectoryRule {
    match id {
        CliId::Codex => codex::DIRECTORIES,
        CliId::Deepseek => deepseek::DIRECTORIES,
        CliId::Hermes => hermes::DIRECTORIES,
        CliId::Claude => claude::DIRECTORIES,
        CliId::Antigravity | CliId::Zcode => DirectoryRule::Native(None),
    }
}

pub fn executable_candidates(id: CliId, home: Option<&Path>) -> Vec<PathBuf> {
    match id {
        CliId::Codex => codex::bundled::executable_candidates(home),
        CliId::Zcode => zcode::bundled::executable_candidates(home),
        CliId::Claude => claude::bundled::executable_candidates(home),
        _ => Vec::new(),
    }
}

pub fn bundled_app(id: CliId, path: &Path) -> Option<&'static str> {
    match id {
        CliId::Codex => codex::bundled::detect_app(path),
        CliId::Zcode => zcode::bundled::detect_app(path),
        CliId::Claude => claude::bundled::detect_app(path),
        _ => None,
    }
}

fn detect_bundled_app(
    path: &Path,
    detect: impl Fn(&Path) -> Option<&'static str>,
) -> Option<&'static str> {
    detect(path).or_else(|| detect(&path.canonicalize().ok()?))
}

pub(crate) fn build_command(id: CliId, executable: &Path) -> Command {
    match id {
        CliId::Zcode => zcode::bundled::build_command(executable),
        _ => None,
    }
    .unwrap_or_else(|| Command::new(executable))
}

pub(crate) fn account_auth(id: CliId, path: Option<&Path>) -> Option<CliAccountAuth> {
    match id {
        CliId::Zcode => zcode::bundled::account_auth(path?),
        _ => None,
    }
}

pub fn supports_model_override(id: CliId) -> bool {
    match id {
        CliId::Codex
        | CliId::Antigravity
        | CliId::Claude
        | CliId::Zcode
        | CliId::Deepseek
        | CliId::Hermes => true,
    }
}

pub fn supports_reasoning_override(id: CliId) -> bool {
    match id {
        CliId::Codex
        | CliId::Antigravity
        | CliId::Claude
        | CliId::Zcode
        | CliId::Deepseek
        | CliId::Hermes => true,
    }
}

pub fn supports_approval(id: CliId) -> bool {
    matches!(
        id,
        CliId::Codex | CliId::Antigravity | CliId::Deepseek | CliId::Zcode
    )
}

fn auto_review_enabled(config: &CliConfig) -> bool {
    config.id.supports_auto_review()
        && config.permission == PermissionMode::AllowEdits
        && config.auto_review
        && !config.interactive_approval
}

pub fn supports_output_schema(config: &CliConfig) -> bool {
    match config.id {
        CliId::Codex => true,
        CliId::Antigravity | CliId::Claude => !config.interactive_approval,
        CliId::Zcode | CliId::Deepseek | CliId::Hermes => false,
    }
}

pub(crate) struct SummaryCapabilities {
    pub supported: bool,
    pub output_schema: bool,
}

pub(crate) fn summary_capabilities(config: &CliConfig) -> SummaryCapabilities {
    let mut unattended = config.clone();
    unattended.interactive_approval = false;
    SummaryCapabilities {
        supported: read_only_restriction(config.id).is_none() && supports_cancellation(config.id),
        output_schema: supports_output_schema(&unattended),
    }
}

pub async fn check_output_schema(
    id: CliId,
    executable: &Path,
    environment: &crate::executables::ExecutableEnvironment,
    resume: bool,
) -> Result<(), ApiError> {
    match id {
        CliId::Codex => codex::check_output_schema(executable, environment, resume).await,
        CliId::Antigravity => antigravity::check_output_schema(executable, environment).await,
        CliId::Claude => claude::check_output_schema(executable, environment).await,
        _ => Err(ApiError::new(
            "unsupported_capability",
            "This CLI does not support output_schema",
        )),
    }
}

pub(crate) async fn zcode_model_catalog(home: Option<&Path>) -> CliModelCatalog {
    zcode::model_catalog(home).await
}

pub(crate) fn zcode_reasoning_levels() -> Vec<String> {
    zcode::reasoning_levels()
}

pub(crate) fn validate_model_settings(
    id: CliId,
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<(), ApiError> {
    match id {
        CliId::Zcode => zcode::validate_model_settings(model, effort)?,
        CliId::Deepseek => {
            if let Some(model) = model {
                deepseek::model::ModelRoute::parse(model)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub(crate) async fn cli_account_provider(
    auth: CliAccountAuth,
    home: Option<&Path>,
) -> Result<Option<&'static str>, ApiError> {
    match auth {
        CliAccountAuth::ZcodeCodingPlan => zcode::account_provider(home).await,
    }
}

pub(crate) fn configure_cli_logout(auth: CliAccountAuth, command: &mut Command) {
    match auth {
        CliAccountAuth::ZcodeCodingPlan => zcode::bundled::configure_logout(command),
    }
}

pub(crate) fn confirm_cli_logout(auth: CliAccountAuth, output: &Output) -> bool {
    match auth {
        CliAccountAuth::ZcodeCodingPlan => zcode::bundled::confirm_logout(output),
    }
}

pub(crate) async fn query_models(
    id: CliId,
    executable: &Path,
    environment: &ExecutableEnvironment,
    model: Option<&str>,
    timeout: std::time::Duration,
) -> Result<CliModelCatalog, ApiError> {
    if id == CliId::Deepseek {
        return deepseek::catalog::query_models(executable, environment, model, timeout).await;
    }
    let directory = tempfile::tempdir().map_err(crate::internal)?;
    let command = || environment.command(id, executable, directory.path());
    tokio::time::timeout(timeout, async {
        match id {
            CliId::Codex => codex::query_models(command()).await,
            CliId::Antigravity => antigravity::query_models(command(), command()).await,
            CliId::Hermes => hermes::query_models(command()).await,
            CliId::Claude => claude::query_models(command(), command()).await,
            CliId::Zcode => Ok(zcode_model_catalog(environment.home.as_deref()).await),
            CliId::Deepseek => unreachable!(),
        }
    })
    .await
    .map_err(|_| query_timeout())?
}

fn effort_values(text: &str) -> Vec<String> {
    let mut values = Vec::new();
    for value in text.split(|character: char| {
        !character.is_ascii_alphanumeric() && character != '_' && character != '-'
    }) {
        if matches!(value, "or" | "and") || value.is_empty() {
            continue;
        }
        if !values.iter().any(|current| current == value) {
            values.push(value.to_owned());
        }
    }
    values
}

pub(crate) fn native_mode(config: &CliConfig) -> Option<String> {
    let mode = match config.id {
        CliId::Codex => codex::native_mode(config.permission),
        CliId::Claude => claude::native_mode(config.permission),
        CliId::Zcode if config.interactive_approval => {
            zcode::approval::native_mode(config.permission)
        }
        CliId::Zcode => zcode::native_mode(config.permission),
        CliId::Antigravity if config.interactive_approval => {
            antigravity::approval_mode(config.permission)
        }
        CliId::Antigravity => antigravity::native_mode(config),
        CliId::Deepseek => deepseek::native_mode(config),
        CliId::Hermes => return None,
    };
    Some(mode.to_owned())
}

pub(crate) fn sandbox_summary(config: &CliConfig) -> Option<pivor_core::CodexSandboxSummary> {
    (config.id == CliId::Codex).then(|| {
        let (network_access, writable_roots) = codex::sandbox_options(config);
        pivor_core::CodexSandboxSummary {
            network_access,
            writable_root_count: writable_roots.len() as u32,
        }
    })
}

pub(crate) fn antigravity_sandbox_summary(
    config: &CliConfig,
) -> Option<pivor_core::AntigravitySandboxSummary> {
    (config.id == CliId::Antigravity).then(|| {
        let (allowed_domains, writable_roots) = antigravity::sandbox_options(config);
        pivor_core::AntigravitySandboxSummary {
            allowed_domain_count: allowed_domains.len() as u32,
            writable_root_count: writable_roots.len() as u32,
        }
    })
}

pub(crate) struct PreparedCommand {
    pub command: Command,
    pub temporary_file: Option<tempfile::TempPath>,
    pub resolved_settings: ResolvedSettings,
}

#[derive(Clone, Copy)]
pub(crate) struct CommandResume<'a> {
    pub id: &'a str,
    pub deepseek_restore_auto: bool,
}

#[derive(Debug, Default)]
pub(crate) struct ResolvedSettings {
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
}

impl ResolvedSettings {
    pub fn new(model: Option<&str>, reasoning_effort: Option<&str>) -> Self {
        Self {
            model: model
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
            reasoning_effort: reasoning_effort
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
        }
    }
}

pub(crate) async fn prepare_command(
    config: &CliConfig,
    request: &StartTaskRequest,
    resume: Option<CommandResume<'_>>,
    executable: &Path,
    cwd: &Path,
    environment: &ExecutableEnvironment,
    data_dir: &Path,
) -> Result<PreparedCommand, ApiError> {
    let session_id = resume.map(|session| session.id);
    let mut command = environment.command(config.id, executable, cwd);
    if config.interactive_approval {
        match config.id {
            CliId::Codex => codex::interactive_command(&mut command, config)?,
            CliId::Antigravity => antigravity::interactive_command(&mut command, config),
            CliId::Zcode => {
                return Ok(zcode::approval::prepare_command(
                    command, config, request, session_id, cwd,
                ));
            }
            CliId::Deepseek => {
                return deepseek::prepare_interactive_command(
                    command,
                    config,
                    request,
                    executable,
                    cwd,
                    environment,
                    data_dir,
                )
                .await;
            }
            _ => {
                return Err(ApiError::new(
                    "unsupported_capability",
                    "This CLI cannot request approvals",
                ));
            }
        }
        return Ok(PreparedCommand {
            command,
            temporary_file: None,
            resolved_settings: ResolvedSettings::default(),
        });
    }
    let mut temporary_file = None;
    let mut resolved_settings = ResolvedSettings::default();
    if matches!(config.id, CliId::Codex | CliId::Antigravity)
        && let Some(schema) = &request.output_schema
    {
        let contents = serde_json::to_vec(schema).map_err(crate::internal)?;
        temporary_file = Some(
            RuntimeFileKind::OutputSchema
                .write(data_dir, &contents)
                .map_err(crate::internal)?,
        );
    }
    match config.id {
        CliId::Codex => codex::configure_command(
            &mut command,
            config,
            request,
            session_id,
            temporary_file.as_deref(),
        ),
        CliId::Antigravity => antigravity::configure_command(
            &mut command,
            config,
            request,
            session_id,
            temporary_file.as_deref(),
        ),
        CliId::Zcode => {
            zcode::configure_command(&mut command, config, request, session_id);
            if session_id.is_none() {
                temporary_file = zcode::configure_model(
                    &mut command,
                    environment.home.as_deref(),
                    data_dir,
                    config.model.as_deref(),
                    request.reasoning_effort.as_deref(),
                )
                .await?;
            }
            Ok(())
        }
        CliId::Deepseek => {
            let (patch, settings) = deepseek::write_runtime_config_with_overrides(
                data_dir,
                executable,
                environment,
                cwd,
                config,
                request.reasoning_effort.as_deref(),
                resume,
            )
            .await?;
            deepseek::configure_command(&mut command, config, request, session_id, &patch)?;
            temporary_file = Some(patch);
            resolved_settings = settings;
            Ok(())
        }
        CliId::Hermes => hermes::configure_command(
            &mut command,
            config,
            request,
            session_id,
            environment.directories(config.id).execution.as_deref(),
        ),
        CliId::Claude => claude::configure_command(&mut command, config, request, session_id),
    }?;
    Ok(PreparedCommand {
        command,
        temporary_file,
        resolved_settings,
    })
}

fn first_nonblank<'a>(values: impl IntoIterator<Item = &'a Value>) -> Option<&'a str> {
    values
        .into_iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .find(|value| !value.is_empty())
}

fn ingest_output(output: &mut ParsedOutput, id: CliId, kind: &str, value: &Value) {
    match id {
        CliId::Codex => codex::ingest_output(output, kind, value),
        CliId::Antigravity => antigravity::ingest_output(output, kind, value),
        CliId::Zcode => zcode::ingest_output(output, kind, value),
        CliId::Deepseek => deepseek::ingest_output(output, kind, value),
        CliId::Hermes => hermes::ingest_output(output, kind, value),
        CliId::Claude => claude::ingest_output(output, kind, value),
    }
}

fn execution_steps(id: CliId, kind: &str, value: &Value) -> Vec<ExecutionStep> {
    match id {
        CliId::Codex => codex::execution_steps(kind, value),
        CliId::Antigravity => antigravity::execution_steps(kind, value),
        CliId::Zcode => zcode::execution_steps(kind, value),
        CliId::Deepseek => deepseek::execution_steps(kind, value),
        CliId::Hermes => hermes::execution_steps(kind, value),
        CliId::Claude => claude::execution_steps(kind, value),
    }
}

pub(crate) enum EventRetention {
    All,
    Zcode(zcode::StderrFilter),
}

impl EventRetention {
    pub(crate) fn for_cli(id: CliId) -> Self {
        match id {
            CliId::Zcode => Self::Zcode(zcode::StderrFilter::default()),
            _ => Self::All,
        }
    }

    pub(crate) fn retains(
        &mut self,
        stderr: bool,
        kind: &str,
        steps: &[ExecutionStep],
        line: &str,
    ) -> bool {
        match self {
            Self::All => true,
            Self::Zcode(filter) if stderr => filter.retains(line),
            Self::Zcode(_) => zcode::retains_event(kind, steps),
        }
    }
}

fn execution_step(
    id: Option<&str>,
    title: impl AsRef<str>,
    state: ExecutionStepState,
    kind: Option<ExecutionStepKind>,
    detail: Option<&str>,
) -> ExecutionStep {
    ExecutionStep {
        id: id.map(str::to_owned),
        title: normalize_step_text(title.as_ref(), MAX_STEP_TITLE_BYTES),
        state,
        kind,
        detail: detail
            .map(|text| normalize_step_text(text, MAX_STEP_DETAIL_BYTES))
            .filter(|text| !text.is_empty()),
        exit_code: None,
    }
}

fn normalize_step_text(text: &str, limit: usize) -> String {
    let mut normalized = String::new();
    for word in text.split_whitespace() {
        let separator = usize::from(!normalized.is_empty());
        let remaining = limit.saturating_sub(normalized.len() + separator);
        let end = word.floor_char_boundary(remaining);
        if end == 0 {
            break;
        }
        if separator != 0 {
            normalized.push(' ');
        }
        normalized.push_str(&word[..end]);
        if end < word.len() {
            break;
        }
    }
    normalized
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct TurnEvidence {
    pub state: TaskState,
    pub exit_code: Option<i32>,
    pub answer: Option<AnswerEvidence>,
    pub actions: Vec<ActionEvidence>,
    pub diagnostics: Vec<DiagnosticEvidence>,
    pub completeness: EvidenceCompleteness,
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct AnswerEvidence {
    pub kind: AnswerKind,
    pub text: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AnswerKind {
    Final,
    Structured,
    Partial,
    Legacy,
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct ActionEvidence {
    pub id: Option<String>,
    pub kind: ActionKind,
    pub state: ActionState,
    pub label: String,
    pub detail: Option<String>,
    pub exit_code: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ActionKind {
    Command,
    FileChange,
    Tool,
    Verification,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ActionState {
    Completed,
    Failed,
    Incomplete,
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct DiagnosticEvidence {
    pub message: String,
    pub category: Option<TaskFailureCategory>,
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct EvidenceCompleteness {
    pub output_incomplete: Option<bool>,
    pub event_history_truncated: bool,
    pub tool_trace_available: bool,
    pub actions_omitted: usize,
}

pub(crate) struct EvidencePolicy {
    pub max_answer_bytes: usize,
    pub max_actions: usize,
    pub include_recovered_diagnostics: bool,
}

impl Default for EvidencePolicy {
    fn default() -> Self {
        Self {
            max_answer_bytes: 8 * 1024,
            max_actions: 32,
            include_recovered_diagnostics: false,
        }
    }
}

pub(crate) fn handoff_evidence(task: &TaskRecord, policy: &EvidencePolicy) -> TurnEvidence {
    match task.cli_id {
        CliId::Codex => codex::handoff_evidence(task, policy),
        CliId::Antigravity => antigravity::handoff_evidence(task, policy),
        CliId::Zcode => zcode::handoff_evidence(task, policy),
        CliId::Deepseek => deepseek::handoff_evidence(task, policy),
        CliId::Hermes => hermes::handoff_evidence(task, policy),
        CliId::Claude => claude::handoff_evidence(task, policy),
    }
}

fn turn_evidence(
    task: &TaskRecord,
    policy: &EvidencePolicy,
    answer: Option<AnswerEvidence>,
    mut actions: Vec<ActionEvidence>,
    diagnostics: Vec<DiagnosticEvidence>,
    tool_trace_available: bool,
) -> TurnEvidence {
    let actions_omitted = actions.len().saturating_sub(policy.max_actions);
    if actions_omitted > 0 {
        let mut failed_commands = HashSet::new();
        let mut ranked: Vec<_> = actions
            .iter()
            .enumerate()
            .map(|(index, action)| {
                let command = action.detail.as_deref().unwrap_or(&action.label);
                let rank = match (action.state, action.kind) {
                    (ActionState::Failed, ActionKind::Command | ActionKind::Verification) => {
                        failed_commands.insert(command);
                        0
                    }
                    (ActionState::Failed, _) => 0,
                    (ActionState::Completed, ActionKind::Command | ActionKind::Verification)
                        if failed_commands.remove(command) =>
                    {
                        1
                    }
                    (_, ActionKind::Verification | ActionKind::FileChange) => 2,
                    (_, ActionKind::Command) => 3,
                    (_, ActionKind::Tool) => 4,
                };
                (index, rank)
            })
            .collect();
        ranked.sort_by_key(|(_, rank)| *rank);
        let mut selected: Vec<_> = ranked
            .into_iter()
            .take(policy.max_actions)
            .map(|(index, _)| index)
            .collect();
        selected.sort_unstable();
        actions = actions
            .into_iter()
            .enumerate()
            .filter_map(|(index, action)| selected.binary_search(&index).ok().map(|_| action))
            .collect();
    }
    let output_incomplete = match (task.output_source_truncated, task.output_storage_shortfall) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (source, _) => source,
    };
    TurnEvidence {
        state: task.state,
        exit_code: task.exit_code,
        answer,
        actions,
        diagnostics,
        completeness: EvidenceCompleteness {
            output_incomplete,
            event_history_truncated: task.events.first().is_some_and(|event| event.sequence > 1),
            tool_trace_available,
            actions_omitted,
        },
    }
}

fn output_answer(
    task: &TaskRecord,
    policy: &EvidencePolicy,
    confirmed: bool,
) -> Option<AnswerEvidence> {
    let Some(span) = task.answer_span else {
        let kind = if confirmed {
            AnswerKind::Legacy
        } else {
            AnswerKind::Partial
        };
        let truncated = task.output_next_offset.is_some()
            || task.output_offset.is_some_and(|offset| offset > 0)
            || task
                .output_source_truncated
                .unwrap_or(task.output_truncated)
            || task.output_storage_shortfall == Some(true);
        return answer_evidence(&task.output, kind, truncated, policy);
    };
    if span.start >= span.end {
        return None;
    }
    let offset = task.output_offset.unwrap_or(0);
    let start = usize::try_from(u64::from(span.start).checked_sub(offset)?).ok()?;
    let end = usize::try_from(u64::from(span.end).checked_sub(offset)?).ok()?;
    let text = task.output.get(start..end.min(task.output.len()))?;
    let truncated = end > task.output.len()
        || (task.output_source_truncated == Some(true)
            && u64::from(span.end)
                >= task
                    .output_total_bytes
                    .unwrap_or(offset + task.output.len() as u64));
    answer_evidence(
        text,
        explicit_answer_kind(task, confirmed),
        truncated,
        policy,
    )
}

fn explicit_answer_kind(task: &TaskRecord, confirmed: bool) -> AnswerKind {
    if !confirmed {
        return AnswerKind::Partial;
    }
    match &task.validation {
        Some(OutputValidation::Valid) => AnswerKind::Structured,
        Some(OutputValidation::Invalid { reason, .. }) if reason != "not_json" => {
            AnswerKind::Structured
        }
        _ => AnswerKind::Final,
    }
}

fn answer_evidence(
    text: &str,
    kind: AnswerKind,
    truncated: bool,
    policy: &EvidencePolicy,
) -> Option<AnswerEvidence> {
    let text = text.trim();
    let end = text.floor_char_boundary(policy.max_answer_bytes);
    (end != 0).then(|| AnswerEvidence {
        kind,
        text: text[..end].into(),
        truncated: truncated || end < text.len(),
    })
}

fn evidence_steps(
    task: &TaskRecord,
    include_event: impl Fn(&TaskEvent) -> bool,
) -> impl Iterator<Item = &ExecutionStep> {
    task.events
        .iter()
        .filter(move |event| include_event(event))
        .flat_map(|event| &event.steps)
}

fn action_evidence<'a>(
    steps: impl IntoIterator<Item = &'a ExecutionStep>,
    unnamed_tools: bool,
) -> Vec<ActionEvidence> {
    let mut latest = HashMap::new();
    let mut actions: Vec<(usize, ExecutionStep)> = Vec::new();
    for (position, step) in steps.into_iter().enumerate() {
        if step.kind == Some(ExecutionStepKind::Message)
            || step.state == ExecutionStepState::Information
        {
            continue;
        }
        if let Some(id) = step.id.as_deref().filter(|id| !id.is_empty()) {
            let index = latest.entry(id).or_insert(actions.len());
            if let Some((recorded_at, current)) = actions.get_mut(*index) {
                if current.state == ExecutionStepState::Failed
                    && step.state == ExecutionStepState::Completed
                {
                    let mut retry = current.clone();
                    retry.exit_code = None;
                    merge_action_step(&mut retry, step);
                    *index = actions.len();
                    actions.push((position, retry));
                } else {
                    let previous_state = current.state;
                    merge_action_step(current, step);
                    if current.state != previous_state {
                        *recorded_at = position;
                    }
                }
                continue;
            }
        }
        actions.push((position, step.clone()));
    }

    actions.sort_unstable_by_key(|(position, _)| *position);
    actions
        .into_iter()
        .filter_map(|(_, step)| {
            use ExecutionStepKind::*;
            let state = match step.state {
                ExecutionStepState::Failed => ActionState::Failed,
                ExecutionStepState::Completed => ActionState::Completed,
                _ => ActionState::Incomplete,
            };
            let label = clean_label(&step.title, MAX_STEP_TITLE_BYTES);
            let detail = step
                .detail
                .as_deref()
                .map(|text| clean_label(text, MAX_STEP_DETAIL_BYTES))
                .filter(|text| !text.is_empty());
            let kind = match step.kind {
                Some(Command) if verification_command(detail.as_deref().unwrap_or(&label)) => {
                    ActionKind::Verification
                }
                Some(Command) => ActionKind::Command,
                Some(FileChange) => ActionKind::FileChange,
                Some(Tool | McpTool) => ActionKind::Tool,
                Some(FileRead | Search) if state == ActionState::Failed => ActionKind::Tool,
                None if unnamed_tools => ActionKind::Tool,
                _ => return None,
            };
            Some(ActionEvidence {
                id: step.id,
                kind,
                state,
                label,
                detail,
                exit_code: step.exit_code,
            })
        })
        .collect()
}

fn merge_action_step(current: &mut ExecutionStep, step: &ExecutionStep) {
    if step.kind.is_some()
        && (current.kind.is_none()
            || matches!(
                current.title.as_str(),
                "" | "Command" | "Tool" | "No command provided" | "Editing files"
            ))
    {
        current.kind = step.kind;
        current.title.clone_from(&step.title);
    }
    if current.detail.is_none() {
        current.detail.clone_from(&step.detail);
    }
    if current.state == ExecutionStepState::Running || step.state != ExecutionStepState::Running {
        current.state = step.state;
        current.exit_code = step.exit_code.or(current.exit_code);
    }
}

fn verification_command(command: &str) -> bool {
    let mut words = command.split_whitespace();
    let executable = words.next().and_then(|word| word.rsplit('/').next());
    match (executable, words.next()) {
        (Some("cargo"), Some("check" | "test" | "clippy"))
        | (Some("go"), Some("test" | "vet"))
        | (Some("pytest" | "eslint" | "tsc"), _)
        | (Some("ruff"), Some("check")) => true,
        (Some("cargo"), Some("fmt")) => words.any(|word| word == "--check"),
        (Some("pnpm" | "npm" | "yarn" | "bun"), Some(subcommand)) => {
            let script = if subcommand == "run" {
                words.next()
            } else {
                Some(subcommand)
            };
            matches!(
                script.and_then(|script| script.split(':').next()),
                Some("test" | "check" | "lint" | "typecheck" | "build")
            )
        }
        _ => false,
    }
}

fn clean_label(text: &str, limit: usize) -> String {
    let text = text.replace(
        |c: char| {
            (c.is_control() && !c.is_whitespace())
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        },
        "",
    );
    normalize_step_text(&text, limit)
}

fn task_diagnostic(task: &TaskRecord) -> Option<DiagnosticEvidence> {
    let failure = task.failure.as_ref();
    let text = failure
        .map(|failure| failure.message.as_str())
        .filter(|text| !text.trim().is_empty())
        .or(task.error.as_deref())?;
    diagnostic(text, failure.map(|failure| failure.category))
}

fn diagnostic(text: &str, category: Option<TaskFailureCategory>) -> Option<DiagnosticEvidence> {
    let message = clean_label(text, 512);
    (!message.is_empty()).then_some(DiagnosticEvidence { message, category })
}

fn tool_step_kind(name: &str) -> ExecutionStepKind {
    use ExecutionStepKind::*;
    let name = name.trim().to_ascii_lowercase();
    if name.starts_with("mcp__") || name.starts_with("mcp_") {
        return McpTool;
    }
    match name.as_str() {
        "bash" | "shell" | "terminal" | "exec" | "execute" | "command" | "exec_command"
        | "run_command" | "shell_command" | "run_shell_command" => Command,
        "edit" | "write" | "multiedit" | "multi_edit" | "edit_file" | "write_file"
        | "file_change" | "replace" | "apply_patch" => FileChange,
        "read" | "read_file" | "readfile" | "file_read" | "view_file" => FileRead,
        "find" | "grep" | "glob" | "search" | "search_files" | "websearch" | "web_search"
        | "webfetch" | "web_fetch" => Search,
        _ => Tool,
    }
}

fn tool_detail<'a>(inputs: impl IntoIterator<Item = &'a Value>) -> Option<String> {
    inputs.into_iter().find_map(|input| {
        let input = match input.as_str() {
            Some(text) => Cow::Owned(serde_json::from_str(text).ok()?),
            None => Cow::Borrowed(input),
        };
        first_nonblank(
            ["command", "pattern", "query", "file_path", "path", "url"].map(|key| &input[key]),
        )
        .map(str::to_owned)
    })
}

fn tool_call_step<'a>(
    id: Option<&str>,
    name: Option<&str>,
    state: ExecutionStepState,
    inputs: impl IntoIterator<Item = &'a Value>,
) -> ExecutionStep {
    let name = name.unwrap_or("Unnamed tool");
    execution_step(
        id,
        format!("Call tool: {name}"),
        state,
        Some(tool_step_kind(name)),
        tool_detail(inputs).as_deref(),
    )
}

fn tool_result_step(id: Option<&str>, failed: bool) -> ExecutionStep {
    let state = if failed {
        ExecutionStepState::Failed
    } else {
        ExecutionStepState::Completed
    };
    execution_step(id, "Tool result", state, None, None)
}

pub fn mcp_config_path(id: CliId, home: &Path) -> PathBuf {
    match id {
        CliId::Codex => codex::mcp_config_path(home),
        CliId::Antigravity => antigravity::mcp_config_path(home),
        CliId::Zcode => zcode::mcp_config_path(home),
        CliId::Deepseek => deepseek::mcp_config_path(home),
        CliId::Hermes => hermes::mcp_config_path(home),
        CliId::Claude => claude::mcp_config_path(home),
    }
}

pub fn load_mcp_config(
    id: CliId,
    original: &[u8],
    home: &Path,
    read_config: fn(&Path) -> Result<Vec<u8>, ApiError>,
) -> Result<(Vec<u8>, Vec<u8>), ApiError> {
    match id {
        CliId::Zcode => zcode::load_mcp_config(original, home, read_config),
        _ => Ok((original.to_vec(), Vec::new())),
    }
}

pub fn merge_mcp_config(
    id: CliId,
    bytes: &[u8],
    server: &Value,
    replace: bool,
) -> Result<(Vec<u8>, bool), ApiError> {
    match id {
        CliId::Codex => codex::merge_mcp_config(bytes, server, replace),
        CliId::Antigravity => antigravity::merge_mcp_config(bytes, server, replace),
        CliId::Zcode => zcode::merge_mcp_config(bytes, server, replace),
        CliId::Deepseek => deepseek::merge_mcp_config(bytes, server, replace),
        CliId::Hermes => hermes::merge_mcp_config(bytes, server, replace),
        CliId::Claude => claude::merge_mcp_config(bytes, server, replace),
    }
}

pub fn configured_mcp_command(id: CliId, bytes: &[u8]) -> Option<String> {
    match id {
        CliId::Codex => codex::configured_mcp_command(bytes),
        CliId::Deepseek => deepseek::configured_mcp_command(bytes),
        CliId::Hermes => hermes::configured_mcp_command(bytes),
        CliId::Antigravity => antigravity::configured_mcp_command(bytes),
        CliId::Claude => claude::configured_mcp_command(bytes),
        CliId::Zcode => zcode::configured_mcp_command(bytes),
    }
}

pub fn mcp_item_label(id: CliId) -> &'static str {
    match id {
        CliId::Deepseek => "MCP plugin configuration",
        _ => "MCP configuration",
    }
}

pub fn decorate_mcp_item(id: CliId, home: &Path, shared_loaded: bool, item: &mut McpCheckItem) {
    match id {
        CliId::Zcode if shared_loaded => {
            if item.state == McpCheckItemState::Ready {
                item.state = McpCheckItemState::Outdated;
                item.detail = "The pivor MCP entry in the shared file matches. Update the connection to install it in the native configuration".into();
            }
            item.detail.push_str(&format!(
                ". The native configuration update preserves the servers in the shared file {} and leaves that file intact",
                zcode::shared_config_path(home).display()
            ));
        }
        CliId::Deepseek => {
            item.detail = format!(
                "Harness Web profile @deepseek-ai/dsh-mcp-client plugin entry and pivor configuration: {}",
                item.detail
            );
        }
        _ => {}
    }
}

pub fn shared_config_path(id: CliId, home: &Path) -> Option<PathBuf> {
    (id == CliId::Zcode).then(|| zcode::shared_config_path(home))
}

pub fn extra_detection_paths(id: CliId, home: &Path) -> Vec<PathBuf> {
    match id {
        CliId::Antigravity => antigravity::extra_detection_paths(home),
        _ => Vec::new(),
    }
}

pub fn plugin_files(id: CliId, home: &Path) -> Vec<PluginFile> {
    match id {
        CliId::Codex => codex::plugin_files(home),
        CliId::Antigravity => antigravity::plugin_files(home),
        CliId::Deepseek => deepseek::plugin_files(home),
        CliId::Zcode => zcode::plugin_files(home),
        CliId::Hermes => hermes::plugin_files(home),
        CliId::Claude => claude::plugin_files(home),
    }
}

pub fn obsolete_plugin_files(id: CliId, home: &Path) -> Vec<PathBuf> {
    match id {
        CliId::Antigravity => antigravity::obsolete_plugin_files(home),
        _ => Vec::new(),
    }
}

pub fn legacy_cleanup_paths(id: CliId, home: &Path) -> Vec<PathBuf> {
    match id {
        CliId::Antigravity => antigravity::legacy_cleanup_paths(home),
        _ => Vec::new(),
    }
}

pub fn has_legacy_cleanup(id: CliId, bytes: &[u8]) -> bool {
    match id {
        CliId::Antigravity => antigravity::has_legacy_global_pivor(bytes),
        _ => false,
    }
}

pub fn remove_legacy_mcp_entry(id: CliId, bytes: &[u8]) -> Option<Vec<u8>> {
    match id {
        CliId::Antigravity => antigravity::remove_legacy_global_pivor(bytes),
        _ => None,
    }
}

pub fn supports_cancellation(id: CliId) -> bool {
    unconfirmed_execution(id).is_none()
}

pub struct UnconfirmedExecution {
    pub disconnect_message: &'static str,
    pub resume_message: &'static str,
}

pub fn unconfirmed_execution(id: CliId) -> Option<&'static UnconfirmedExecution> {
    match id {
        CliId::Hermes => Some(&hermes::UNCONFIRMED_EXECUTION),
        _ => None,
    }
}

pub fn unconfirmed_task_execution(task: &TaskRecord) -> Option<&'static UnconfirmedExecution> {
    if task.state != TaskState::Interrupted {
        return None;
    }
    unconfirmed_execution(task.cli_id).or_else(|| {
        deepseek_stop_unconfirmed(task.cli_id, task.failure.as_ref()?.code.as_deref())
            .then_some(&deepseek::UNCONFIRMED_STOP)
    })
}

fn deepseek_stop_unconfirmed(id: CliId, code: Option<&str>) -> bool {
    id == CliId::Deepseek && code == Some(deepseek::UNCONFIRMED_STOP_CODE)
}

pub fn stop_unconfirmed(
    id: CliId,
    state: TaskState,
    started: bool,
    process_pending: bool,
    failure_code: Option<&str>,
) -> bool {
    match state {
        TaskState::Interrupted => {
            process_pending
                || (started && unconfirmed_execution(id).is_some())
                || deepseek_stop_unconfirmed(id, failure_code)
        }
        TaskState::Failed => process_pending,
        _ => false,
    }
}

pub fn read_only_restriction(id: CliId) -> Option<&'static str> {
    match id {
        CliId::Hermes => Some(hermes::READ_ONLY_RESTRICTION),
        _ => None,
    }
}

fn invalid_mcp_config() -> ApiError {
    ApiError::new(
        "invalid_config",
        "Invalid configuration format. Fix it and rescan. The original file is unchanged",
    )
}

fn mcp_conflict() -> ApiError {
    ApiError::new(
        "mcp_conflict",
        "A different pivor configuration exists. Confirm to replace it",
    )
}

fn merge_json_mcp_config(
    bytes: &[u8],
    server: &Value,
    replace: bool,
    keys: &[&str],
    server_name: &str,
    legacy_name: Option<&str>,
) -> Result<(Vec<u8>, bool), ApiError> {
    let mut doc: Value = if bytes.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(bytes).map_err(|_| invalid_mcp_config())?
    };
    let mut target = &mut doc;
    for key in keys {
        target = target
            .as_object_mut()
            .ok_or_else(invalid_mcp_config)?
            .entry(*key)
            .or_insert_with(|| json!({}));
    }
    let servers = target.as_object_mut().ok_or_else(invalid_mcp_config)?;
    let current = servers.get(server_name);
    let legacy = legacy_name.and_then(|name| servers.get(name));
    if current == Some(server) && legacy.is_none() {
        return Ok((bytes.to_vec(), false));
    }
    if !replace
        && (current.is_some_and(|value| value != server)
            || legacy.is_some_and(|value| value != server))
    {
        return Err(mcp_conflict());
    }
    if let Some(name) = legacy_name {
        servers.remove(name);
    }
    servers.insert(server_name.into(), server.clone());
    let mut bytes = serde_json::to_vec_pretty(&doc).map_err(crate::internal)?;
    bytes.push(b'\n');
    Ok((bytes, true))
}
