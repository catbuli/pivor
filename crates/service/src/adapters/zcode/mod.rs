use super::{CliLoginError, invalid_mcp_config, merge_json_mcp_config};
use crate::{
    clis::{ParsedOutput, ResolvedSettings},
    files::RuntimeFileKind,
    models::query_error,
    process::read_bounded,
};
use pivor_core::{
    ApiError, CliConfig, CliId, CliLoginResult, CliModel, CliModelCatalog, ExecutionStep,
    ExecutionStepKind, ExecutionStepState, MAX_LOG_BYTES, PermissionMode, StartTaskRequest,
    TaskFailureCategory,
};
use serde::{Deserialize, de::IgnoredAny};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::LazyLock;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

const SKILL_VERSION: &str = "5";
const SKILL_TEMPLATE: &str = include_str!("SKILL.md");
const PERSONAL_CONFIG: &str = "ZCODE_PERSONAL_PROVIDER_CONFIG_FILE";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlanModels {
    models: Vec<String>,
    reasoning_levels: Vec<String>,
}

static PLAN_MODELS: LazyLock<PlanModels> = LazyLock::new(|| {
    serde_json::from_str(include_str!("plan-models.json")).expect("ZCode plan models must be valid")
});

pub(crate) fn zcode_command(executable: &Path) -> Command {
    #[cfg(target_os = "macos")]
    if let Some((runtime, entry)) = bundled_runtime(executable) {
        let mut command = Command::new(runtime);
        command
            .env("ELECTRON_RUN_AS_NODE", "1")
            .arg("--import")
            .arg(bundled_keyring_preload())
            .arg(entry);
        return command;
    }
    Command::new(executable)
}

#[cfg(target_os = "macos")]
fn bundled_runtime(executable: &Path) -> Option<(PathBuf, PathBuf)> {
    let entry = executable.canonicalize().ok()?;
    let resources = entry.parent()?.parent()?;
    if entry.strip_prefix(resources).ok()? != Path::new("glm/zcode.cjs")
        || resources.file_name()? != "Resources"
    {
        return None;
    }
    let contents = resources.parent()?;
    let runtime = contents.join("MacOS/ZCode");
    (contents.file_name()? == "Contents"
        && contents.parent()?.extension()? == "app"
        && runtime.is_file()
        && resources.join("app.asar").is_file())
    .then_some((runtime, entry))
}

#[cfg(target_os = "macos")]
fn bundled_keyring_preload() -> String {
    use std::fmt::Write;
    let mut url = String::from("data:text/javascript,");
    for byte in include_bytes!("keyring-preload.mjs") {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(byte) {
            url.push(char::from(*byte));
        } else {
            write!(url, "%{byte:02X}").expect("writing to a string cannot fail");
        }
    }
    url
}

pub fn executable_candidates(home: Option<&Path>) -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let applications = home
            .map(|home| home.join("Applications"))
            .into_iter()
            .chain(std::iter::once(PathBuf::from("/Applications")));
        applications
            .map(|path| path.join("ZCode.app/Contents/Resources/glm/zcode.cjs"))
            .collect()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = home;
        Vec::new()
    }
}

pub(super) fn native_mode(permission: PermissionMode) -> &'static str {
    match permission {
        PermissionMode::ReadOnly => "plan",
        PermissionMode::AllowEdits => "edit",
    }
}

pub fn configure_command(
    command: &mut Command,
    executable: &Path,
    config: &CliConfig,
    request: &StartTaskRequest,
    session_id: Option<&str>,
) {
    configure_bundled_provider(command, executable);
    command
        .args(["--output-format", "stream-json", "--no-color", "--mode"])
        .arg(native_mode(config.permission))
        .arg("--cwd")
        .arg(&request.cwd);
    if let Some(session_id) = session_id {
        command.args(["--resume", session_id]);
    }
    command.arg("--prompt").arg(&request.prompt);
}

pub(super) fn validate_model_settings(
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<(), ApiError> {
    if model.is_some_and(|model| !PLAN_MODELS.models.iter().any(|id| id == model)) {
        return Err(ApiError::new(
            "unsupported_model_override",
            format!(
                "Choose a ZCode personal Coding Plan model: {}",
                PLAN_MODELS.models.join(", ")
            ),
        ));
    }
    if effort.is_some_and(|effort| {
        !PLAN_MODELS
            .reasoning_levels
            .iter()
            .any(|level| level == effort)
    }) {
        return Err(ApiError::new(
            "unsupported_reasoning_effort",
            format!(
                "Choose a ZCode reasoning level: {}",
                PLAN_MODELS.reasoning_levels.join(", ")
            ),
        ));
    }
    Ok(())
}

pub(super) async fn configure_model(
    command: &mut Command,
    home: Option<&Path>,
    data_dir: &Path,
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<Option<tempfile::TempPath>, ApiError> {
    if model.is_none() && effort.is_none() {
        return Ok(None);
    }
    let family = account_provider(home).await?.ok_or_else(|| {
        ApiError::new(
            "zcode_login_required",
            "Sign in to a ZCode personal Coding Plan to override the model or reasoning level",
        )
    })?;
    let provider_id = format!("account:{family}-individual-coding-plan");
    let configured = if model.is_none() {
        configured_default_model(home).await?
    } else {
        None
    };
    let model = model
        .or_else(|| {
            let (provider, model) = configured.as_deref()?.split_once('/')?;
            (provider == provider_id && PLAN_MODELS.models.iter().any(|id| id == model))
                .then_some(model)
        })
        .ok_or_else(|| {
            ApiError::new(
                "unsupported_model_override",
                "Select a ZCode personal Coding Plan model before overriding its reasoning level",
            )
        })?;
    let path = RuntimeFileKind::ZcodeProviderConfig
        .write(data_dir, &provider_override(&provider_id, model, effort))
        .map_err(crate::internal)?;
    command.env(PERSONAL_CONFIG, path.as_os_str());
    Ok(Some(path))
}

fn provider_override(provider_id: &str, model: &str, effort: Option<&str>) -> Vec<u8> {
    let mut selection = json!({ "providerId": provider_id, "modelId": model });
    if let Some(effort) = effort {
        selection["options"] = json!({ "reasoningLevel": effort });
    }
    json!({
        "schemaVersion": 1,
        "config": {
            "providerConfigRules": { "providerRules": [] },
            "modelConfigRules": { "providerModelRules": [], "manualProviderModelRules": [] },
            "defaultModelSelection": selection,
        },
    })
    .to_string()
    .into_bytes()
}

fn configure_bundled_provider(command: &mut Command, executable: &Path) {
    if std::env::var_os("ZCODE_BUILTIN_PROVIDER_CONFIG_FILE").is_none()
        && let Some(provider) = bundled_provider_path(executable)
    {
        command.env("ZCODE_BUILTIN_PROVIDER_CONFIG_FILE", provider);
    }
}

fn bundled_provider_path(executable: &Path) -> Option<PathBuf> {
    let target = executable.canonicalize().ok()?;
    if target.file_name()? != "zcode.cjs" {
        return None;
    }
    let provider = target
        .parent()?
        .parent()?
        .join("config/provider/zcode-builtin.json");
    provider.is_file().then_some(provider)
}

pub(super) fn reasoning_levels() -> Vec<String> {
    PLAN_MODELS.reasoning_levels.clone()
}

pub(super) async fn model_catalog(home: Option<&Path>) -> CliModelCatalog {
    let default_model = configured_default_model(home).await.ok().flatten();
    CliModelCatalog {
        cli_id: CliId::Zcode,
        models: PLAN_MODELS
            .models
            .iter()
            .map(|model| CliModel {
                id: model.clone(),
                name: model.clone(),
                reasoning_efforts: reasoning_levels(),
                default_reasoning_effort: None,
            })
            .collect(),
        default_model,
        reasoning_efforts: reasoning_levels(),
        model_override: true,
        reasoning_override: true,
        model_list_supported: true,
        detail: "Fixed ZCode personal Coding Plan options for new sessions".into(),
    }
}

async fn configured_default_model(home: Option<&Path>) -> Result<Option<String>, ApiError> {
    let path = std::env::var(PERSONAL_CONFIG)
        .ok()
        .map(|value| PathBuf::from(value.trim()))
        .filter(|path| !path.as_os_str().is_empty())
        .or_else(|| {
            std::env::var("ZCODE_DATA_BASE_DIR")
                .ok()
                .map(|value| PathBuf::from(value.trim()))
                .filter(|path| !path.as_os_str().is_empty())
                .as_deref()
                .or(home)
                .map(|base| base.join(".zcode/v2/provider_config.json"))
        });
    if let Some(path) = path.filter(|path| path.is_absolute()) {
        return read_default_model(&path).await;
    }
    Ok(None)
}

pub(super) async fn account_provider(
    home: Option<&Path>,
) -> Result<Option<&'static str>, ApiError> {
    let path = [
        ("ZCODE_CREDENTIALS_FILE", None),
        ("ZCODE_DATA_BASE_DIR", Some(".zcode/v2/credentials.json")),
    ]
    .into_iter()
    .find_map(|(key, suffix)| {
        let value = std::env::var(key).ok()?;
        let value = value.trim();
        if value.is_empty() {
            return None;
        }
        let path = value
            .strip_prefix("~/")
            .and_then(|tail| home.map(|home| home.join(tail)))
            .unwrap_or_else(|| PathBuf::from(value));
        Some(match suffix {
            Some(suffix) => path.join(suffix),
            None => path,
        })
    })
    .or_else(|| home.map(|home| home.join(".zcode/v2/credentials.json")))
    .filter(|path| path.is_absolute())
    .ok_or_else(account_status_error)?;
    read_account_provider(&path).await
}

async fn read_account_provider(path: &Path) -> Result<Option<&'static str>, ApiError> {
    match tokio::fs::metadata(path).await {
        Ok(metadata) if metadata.is_file() => {}
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        _ => return Err(account_status_error()),
    }
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|_| account_status_error())?;
    let bytes = read_bounded(file, 2 * 1024 * 1024)
        .await
        .map_err(|_| account_status_error())?;
    let entries: BTreeMap<String, IgnoredAny> =
        serde_json::from_slice(&bytes).map_err(|_| account_status_error())?;
    match (
        entries.contains_key("oauth:bigmodel:access_token"),
        entries.contains_key("oauth:zai:access_token"),
    ) {
        (true, false) => Ok(Some("bigmodel")),
        (false, true) => Ok(Some("zai")),
        (false, false) => Ok(None),
        (true, true) => Err(account_status_error()),
    }
}

fn account_status_error() -> ApiError {
    ApiError::new(
        "cli_account_unavailable",
        "Could not determine the stored ZCode account",
    )
}

pub(super) fn configure_logout(command: &mut Command, executable: &Path) {
    configure_bundled_provider(command, executable);
    command.args(["logout", "--json"]);
}

pub(super) fn confirm_logout(output: &Output) -> bool {
    output.status.success()
        && serde_json::from_slice::<Value>(&output.stdout)
            .is_ok_and(|receipt| receipt["status"] == "logged_out")
}

async fn read_default_model(path: &Path) -> Result<Option<String>, ApiError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ProviderConfig {
        schema_version: u32,
        config: ModelConfig,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ModelConfig {
        default_model_selection: Option<ModelSelection>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ModelSelection {
        provider_id: String,
        model_id: String,
    }

    let unreadable = || query_error("Could not read the ZCode provider configuration");
    match tokio::fs::metadata(path).await {
        Ok(metadata) if metadata.is_file() => {}
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        _ => return Err(unreadable()),
    }
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|_| unreadable())?;
    let bytes = read_bounded(file, 2 * 1024 * 1024)
        .await
        .map_err(|_| unreadable())?;
    let unknown = || query_error("Unrecognized ZCode provider configuration");
    let config: ProviderConfig = serde_json::from_slice(&bytes).map_err(|_| unknown())?;
    if config.schema_version != 1 {
        return Err(unknown());
    }
    let Some(selection) = config.config.default_model_selection else {
        return Ok(None);
    };
    if !valid_model_id(&selection.provider_id, b"._-:")
        || !valid_model_id(&selection.model_id, b"._-:/")
    {
        return Err(unknown());
    }
    Ok(Some(format!(
        "{}/{}",
        selection.provider_id, selection.model_id
    )))
}

fn valid_model_id(id: &str, separators: &[u8]) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || separators.contains(&c))
}

pub(crate) enum LoginProvider {
    Bigmodel,
    Zai,
}

impl LoginProvider {
    pub(super) fn parse(provider: Option<&str>) -> Result<Self, ApiError> {
        match provider {
            Some("bigmodel") => Ok(Self::Bigmodel),
            Some("zai") => Ok(Self::Zai),
            _ => Err(ApiError::new(
                "invalid_request",
                "Select BigModel or Z.AI for ZCode login",
            )),
        }
    }

    fn family(&self) -> &'static str {
        match self {
            Self::Bigmodel => "bigmodel",
            Self::Zai => "zai",
        }
    }

    pub(super) fn configure_login(&self, command: &mut Command, executable: &Path) {
        configure_bundled_provider(command, executable);
        command.args(["login", self.family(), "--json"]);
    }

    pub(super) fn login_result(&self, output: &Output) -> Result<CliLoginResult, CliLoginError> {
        if output.status.success() {
            return parse_login_receipt(&output.stdout, self.family());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("Authorization timed out") {
            return Err(CliLoginError::TimedOut);
        }
        if stderr
            .lines()
            .any(|line| line.trim() == "Error: Login succeeded but updating ZCode config failed.")
        {
            return Err(CliLoginError::ModelUpdateFailed);
        }
        Err(CliLoginError::Failed)
    }
}

fn parse_login_receipt(stdout: &[u8], family: &str) -> Result<CliLoginResult, CliLoginError> {
    #[derive(Deserialize)]
    struct Receipt {
        status: String,
        provider: String,
        model: String,
    }
    let receipt: Receipt =
        serde_json::from_slice(stdout).map_err(|_| CliLoginError::InvalidResponse)?;
    let prefix = format!("account:{family}-individual-coding-plan/");
    let model = receipt
        .model
        .strip_prefix(&prefix)
        .ok_or(CliLoginError::InvalidResponse)?;
    if receipt.status != "ready" || receipt.provider != family || !valid_model_id(model, b"._-") {
        return Err(CliLoginError::InvalidResponse);
    }
    Ok(CliLoginResult {
        model: Some(model.into()),
    })
}

fn observe_model_request(output: &mut ParsedOutput, payload: &Value) {
    if !matches!(
        payload["type"].as_str(),
        Some("model_request_started" | "model_request_completed")
    ) || payload["querySource"] != "main_turn"
        || payload["modelCall"]["actorKind"]
            .as_str()
            .is_some_and(|actor| actor != "main")
    {
        return;
    }
    let Some(model) = super::first_nonblank([&payload["modelId"]]) else {
        return;
    };
    let reasoning = &payload["modelCall"]["reasoning"];
    let effort = if reasoning["effectiveState"] == "disabled" {
        Some("none")
    } else {
        [&reasoning["effectiveLevel"], &reasoning["requestedLevel"]]
            .into_iter()
            .filter_map(|level| level.as_str().map(str::trim))
            .find(|level| !level.is_empty() && *level != "unknown")
    };
    if output.set_resolved_model(Some(model)) {
        output.resolved_reasoning_effort = None;
    }
    output.set_resolved_reasoning_effort(effort);
}

pub(crate) async fn zcode_logged_settings(path: &Path) -> Option<ResolvedSettings> {
    if !tokio::fs::symlink_metadata(path).await.ok()?.is_file() {
        return None;
    }
    let mut log = String::new();
    tokio::fs::File::open(path)
        .await
        .ok()?
        .take(MAX_LOG_BYTES as u64)
        .read_to_string(&mut log)
        .await
        .ok()?;
    let mut observed = ParsedOutput::default();
    for line in log.lines().filter(|line| line.contains("model_request_")) {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if entry["stream"] == "stdout"
            && let Some(text) = entry["text"].as_str()
            && let Ok(value) = serde_json::from_str::<Value>(text)
            && value["type"] == "session.updated"
        {
            observe_model_request(&mut observed, &value["payload"]);
        }
    }
    Some(ResolvedSettings {
        model: observed.resolved_model,
        reasoning_effort: observed.resolved_reasoning_effort,
    })
}

pub fn ingest_output(output: &mut ParsedOutput, kind: &str, value: &Value) {
    if kind == "session.updated" {
        observe_model_request(output, &value["payload"]);
    }
    if matches!(
        kind,
        "session.created" | "session.resumed" | "turn.started" | "assistant" | "result"
    ) {
        let values = [&value["message"], &value["result"], value];
        output.set_resolved_model(super::first_nonblank(values.map(|value| &value["model"])));
        output.set_resolved_reasoning_effort(super::first_nonblank(
            values
                .into_iter()
                .flat_map(|value| [&value["reasoningEffort"], &value["reasoning_effort"]]),
        ));
    }
    if matches!(kind, "session.created" | "session.resumed" | "turn.started") {
        output.set_session_id(value["sessionId"].as_str());
    }
    if kind == "model.streaming"
        && value["payload"]["kind"] == "text_delta"
        && let Some(delta) = value["payload"]["delta"].as_str()
    {
        output.append_delta(delta);
    }
    if kind == "assistant"
        && let Some(content) = value["message"]["content"].as_array()
    {
        for block in content {
            if let Some(text) = block["text"].as_str() {
                output.append_answer(text);
            }
        }
    }
    if kind == "turn.failed" {
        let error = &value["payload"]["error"];
        let status = error["attribution"]["statusCode"].as_u64();
        let known_auth_error = [
            error["message"].as_str(),
            error["underlyingErrorMessage"].as_str(),
        ]
        .into_iter()
        .flatten()
        .any(|message| {
            message == "project_token_login_required"
                || message.starts_with("Z.AI rejected the login credential.")
                || message.starts_with("Standalone Account Provider 凭据已经失效:")
        });
        if status == Some(401)
            || matches!(
                error["code"].as_str(),
                Some("project_token_login_required" | "project_token_http_401")
            )
            || known_auth_error
        {
            output.report_failure(error, "ZCode model authentication was rejected");
            if let Some(failure) = &mut output.failure_detail {
                failure.category = TaskFailureCategory::Authentication;
                if status == Some(401) {
                    failure.http_status = Some(401);
                }
            }
        }
    }
    if kind == "result" {
        output.completed = true;
        let result = value.get("result").unwrap_or(value);
        let failed = [value, result]
            .into_iter()
            .any(|event| event["success"] == false || event["is_error"] == true)
            || matches!(
                result["projection"]["status"].as_str(),
                Some("failed" | "error" | "cancelled" | "interrupted")
            );
        let error = result
            .get("error")
            .filter(|error| !error.is_null())
            .unwrap_or(&value["error"]);
        if failed
            && (!error.is_null() || output.failure.is_none())
            && output
                .failure_detail
                .as_ref()
                .is_none_or(|failure| failure.category != TaskFailureCategory::Authentication)
        {
            output.report_failure(error, "ZCode reported a failure");
        }
        if let Some(text) = result.as_str().or_else(|| result["response"].as_str()) {
            output.replace_answer(text);
        }
        output.set_session_id(result["sessionId"].as_str());
    }
}

pub fn mcp_config_path(home: &Path) -> PathBuf {
    home.join(".zcode/cli/config.json")
}

pub fn plugin_files(home: &Path) -> Vec<super::PluginFile> {
    vec![super::PluginFile::delegation_skill(
        home.join(".zcode/skills/pivor/SKILL.md"),
        SKILL_TEMPLATE,
        SKILL_VERSION,
        false,
    )]
}

fn tool_step(payload: &Value) -> Option<ExecutionStep> {
    let id = payload["toolCallId"].as_str().filter(|id| !id.is_empty())?;
    let state = match payload["kind"].as_str()? {
        "scheduled" | "started" | "progress" => ExecutionStepState::Running,
        "result" if payload["result"]["success"] == true => ExecutionStepState::Completed,
        "result" if payload["result"]["success"] == false => ExecutionStepState::Failed,
        "error" => ExecutionStepState::Failed,
        _ => return None,
    };
    let inputs = [&payload["args"], &payload["input"], &payload["arguments"]];
    if let Some(name) = super::first_nonblank([&payload["toolName"]]) {
        return Some(super::tool_call_step(Some(id), Some(name), state, inputs));
    }
    let title = match state {
        ExecutionStepState::Running => "Tool running",
        _ => "Tool result",
    };
    Some(super::execution_step(
        Some(id),
        title,
        state,
        None,
        super::tool_detail(inputs).as_deref(),
    ))
}

pub fn retains_event(kind: &str, steps: &[ExecutionStep]) -> bool {
    !steps.is_empty()
        || !matches!(
            kind,
            "model.streaming" | "message.upserted" | "session.updated" | "session.titleUpdated"
        )
}

pub fn execution_steps(kind: &str, value: &Value) -> Vec<ExecutionStep> {
    let payload = &value["payload"];
    match kind {
        "tool.updated" => return tool_step(payload).into_iter().collect(),
        "model.streaming" if payload["kind"] == "error" => {
            return vec![super::execution_step(
                None,
                "Model stream error",
                ExecutionStepState::Failed,
                None,
                payload["delta"].as_str(),
            )];
        }
        "session.updated" => {
            let (title, state) = match payload["type"].as_str() {
                Some("model_request_failed") => {
                    ("Model request failed", ExecutionStepState::Failed)
                }
                Some("model_retry_scheduled") => {
                    ("Retrying model request", ExecutionStepState::Information)
                }
                Some("model_stream_stalled") => {
                    ("Model stream stalled", ExecutionStepState::Information)
                }
                _ => return Vec::new(),
            };
            return vec![super::execution_step(
                None,
                title,
                state,
                None,
                payload["message"].as_str(),
            )];
        }
        "text" => {
            return vec![super::execution_step(
                None,
                "Response text",
                ExecutionStepState::Information,
                Some(ExecutionStepKind::Message),
                super::first_nonblank([&value["text"], &payload["text"]]),
            )];
        }
        "assistant" | "user" => {}
        _ => return Vec::new(),
    }
    value["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|block| match block["type"].as_str() {
            Some("tool_use") => Some(super::tool_call_step(
                block["id"].as_str(),
                block["name"].as_str(),
                ExecutionStepState::Running,
                [&block["input"]],
            )),
            Some("tool_result") => Some(super::tool_result_step(
                block["tool_use_id"].as_str(),
                block["is_error"] == true,
            )),
            Some("text") => Some(super::execution_step(
                None,
                "Response text",
                ExecutionStepState::Information,
                Some(ExecutionStepKind::Message),
                block["text"].as_str(),
            )),
            _ => None,
        })
        .take(16)
        .collect()
}

pub fn shared_config_path(home: &Path) -> PathBuf {
    home.join(".agents/mcp.json")
}

pub fn load_mcp_config(
    original: &[u8],
    home: &Path,
    read_config: fn(&Path) -> Result<Vec<u8>, ApiError>,
) -> Result<(Vec<u8>, Vec<u8>), ApiError> {
    let mut effective = original.to_vec();
    let mut shared = Vec::new();
    let mut doc: Value = if original.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(original).map_err(|_| invalid_mcp_config())?
    };
    let native = doc.get("mcp").and_then(|mcp| mcp.get("servers"));
    if native.is_none_or(|servers| {
        servers
            .as_object()
            .is_some_and(|servers| servers.is_empty())
    }) {
        shared = read_config(&shared_config_path(home))?;
        if !shared.is_empty() {
            let common: Value =
                serde_json::from_slice(&shared).map_err(|_| invalid_mcp_config())?;
            if let Some(servers) = common.get("mcpServers") {
                if !servers.is_object() {
                    return Err(invalid_mcp_config());
                }
                let mcp = doc
                    .as_object_mut()
                    .ok_or_else(invalid_mcp_config)?
                    .entry("mcp")
                    .or_insert_with(|| json!({}));
                mcp.as_object_mut()
                    .ok_or_else(invalid_mcp_config)?
                    .insert("servers".into(), servers.clone());
                effective = serde_json::to_vec(&doc).map_err(crate::internal)?;
            }
        }
    }
    Ok((effective, shared))
}

pub fn configured_mcp_command(bytes: &[u8]) -> Option<String> {
    let doc: Value = serde_json::from_slice(bytes).ok()?;
    doc["mcp"]["servers"]["pivor"]["command"]
        .as_str()
        .map(str::to_owned)
}

pub fn merge_mcp_config(
    bytes: &[u8],
    server: &Value,
    replace: bool,
) -> Result<(Vec<u8>, bool), ApiError> {
    merge_json_mcp_config(bytes, server, replace, &["mcp", "servers"], "pivor", None)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod skill_tests;
