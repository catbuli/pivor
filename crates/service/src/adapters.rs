mod antigravity;
mod claude;
mod codex;
pub(crate) use codex::RolloutLookup;
mod deepseek;
mod hermes;
pub(crate) mod interaction;
mod zcode;
pub(crate) use zcode::zcode_logged_settings;

use crate::{
    clis::{ParsedOutput, PreparedCommand, ResolvedSettings},
    executables::ExecutableEnvironment,
    files::RuntimeFileKind,
};
use pivor_core::{
    ApiError, CliAccountAuth, CliConfig, CliId, CliLoginResult, CliModelCatalog, ExecutionStep,
    ExecutionStepKind, ExecutionStepState, McpCheckItem, McpCheckItemState, StartTaskRequest,
    TaskState,
};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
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
    id != CliId::Deepseek
}

pub fn supports_reasoning_override(id: CliId) -> bool {
    matches!(
        id,
        CliId::Codex | CliId::Antigravity | CliId::Zcode | CliId::Hermes | CliId::Claude
    )
}

pub fn supports_approval(id: CliId) -> bool {
    matches!(id, CliId::Codex | CliId::Antigravity)
}

pub fn supports_output_schema(config: &CliConfig) -> bool {
    match config.id {
        CliId::Codex => true,
        CliId::Antigravity | CliId::Claude => !config.interactive_approval,
        CliId::Zcode | CliId::Deepseek | CliId::Hermes => false,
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

pub fn unavailable_model_catalog(id: CliId) -> CliModelCatalog {
    CliModelCatalog {
        cli_id: id,
        models: Vec::new(),
        default_model: None,
        reasoning_efforts: Vec::new(),
        model_override: supports_model_override(id),
        reasoning_override: supports_reasoning_override(id),
        model_list_supported: false,
        detail: "This CLI entry point does not support model or reasoning effort overrides. Configure them in the CLI".into(),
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
    if id == CliId::Zcode {
        zcode::validate_model_settings(model, effort)?;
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

pub async fn query_models(
    id: CliId,
    command: Command,
    help: Command,
) -> Result<CliModelCatalog, ApiError> {
    match id {
        CliId::Codex => crate::models::stream_query(command, id).await,
        CliId::Antigravity => antigravity::query_models(command, help).await,
        CliId::Hermes => hermes::query_models(command).await,
        CliId::Claude => claude::query_models(command, help).await,
        _ => Ok(unavailable_model_catalog(id)),
    }
}

pub async fn query_stream_models(
    id: CliId,
    rpc: &mut crate::models::ModelRpc,
) -> Result<CliModelCatalog, ApiError> {
    match id {
        CliId::Codex => codex::query_models(rpc).await,
        CliId::Claude => claude::query_stream_models(rpc).await,
        _ => Err(crate::models::query_error(
            "This CLI does not support a model query stream",
        )),
    }
}

pub(crate) fn native_mode(config: &CliConfig) -> Option<String> {
    let mode = match config.id {
        CliId::Codex => codex::native_mode(config.permission),
        CliId::Claude => claude::native_mode(config.permission),
        CliId::Zcode => zcode::native_mode(config.permission),
        CliId::Antigravity if config.interactive_approval => {
            antigravity::approval_mode(config.permission)
        }
        CliId::Antigravity => antigravity::native_mode(config.permission),
        CliId::Deepseek => deepseek::native_mode(config.permission),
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

pub(crate) async fn prepare_command(
    config: &CliConfig,
    request: &StartTaskRequest,
    session_id: Option<&str>,
    executable: &Path,
    cwd: &Path,
    environment: &ExecutableEnvironment,
    data_dir: &Path,
) -> Result<PreparedCommand, ApiError> {
    let mut command = environment.command(config.id, executable, cwd);
    if config.interactive_approval {
        match config.id {
            CliId::Codex => codex::interactive_command(&mut command, config)?,
            CliId::Antigravity => antigravity::interactive_command(&mut command),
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
            let (patch, settings) =
                deepseek::write_runtime_config(data_dir, executable, environment, cwd).await?;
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

pub fn ingest_output(output: &mut ParsedOutput, id: CliId, kind: &str, value: &Value) {
    match id {
        CliId::Codex => codex::ingest_output(output, kind, value),
        CliId::Antigravity => antigravity::ingest_output(output, kind, value),
        CliId::Zcode => zcode::ingest_output(output, kind, value),
        CliId::Deepseek => deepseek::ingest_output(output, kind, value),
        CliId::Hermes => hermes::ingest_output(output, kind, value),
        CliId::Claude => claude::ingest_output(output, kind, value),
    }
}

pub fn execution_steps(id: CliId, kind: &str, value: &Value) -> Vec<ExecutionStep> {
    match id {
        CliId::Codex => codex::execution_steps(kind, value),
        CliId::Antigravity => antigravity::execution_steps(kind, value),
        CliId::Zcode => zcode::execution_steps(kind, value),
        CliId::Deepseek => deepseek::execution_steps(kind, value),
        CliId::Hermes => hermes::execution_steps(kind, value),
        CliId::Claude => claude::execution_steps(kind, value),
    }
}

pub(crate) fn retains_event(id: CliId, kind: &str, steps: &[ExecutionStep]) -> bool {
    id != CliId::Zcode || zcode::retains_event(kind, steps)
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

pub fn stop_unconfirmed(id: CliId, state: TaskState, started: bool, process_pending: bool) -> bool {
    match state {
        TaskState::Interrupted => {
            process_pending || (started && unconfirmed_execution(id).is_some())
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
