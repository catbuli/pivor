use super::{invalid_mcp_config, merge_json_mcp_config};
use crate::clis::ParsedOutput;
use pivor_core::{
    ApiError, CliConfig, ExecutionStep, ExecutionStepKind, ExecutionStepState, PermissionMode,
    StartTaskRequest,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tokio::process::Command;

const SKILL_VERSION: &str = "5";
const SKILL_TEMPLATE: &str = include_str!("SKILL.md");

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
) -> Result<(), ApiError> {
    configure_bundled_provider(command, executable);
    if config
        .model
        .as_deref()
        .is_some_and(|model| !model.trim().is_empty())
    {
        return Err(ApiError::new(
            "unsupported_model_override",
            "ZCode CLI does not support --model. Select a model in ZCode first",
        ));
    }
    command
        .args(["--output-format", "stream-json", "--no-color", "--mode"])
        .arg(native_mode(config.permission))
        .arg("--cwd")
        .arg(&request.cwd);
    if let Some(session_id) = session_id {
        command.args(["--resume", session_id]);
    }
    command.arg("--prompt").arg(&request.prompt);
    Ok(())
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

pub fn ingest_output(output: &mut ParsedOutput, kind: &str, value: &Value) {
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
    if kind == "result" {
        output.completed = true;
        if value["is_error"] == true || value["success"] == false {
            output.report_failure(&value["error"], "The Agent reported a failure");
        }
        let result = value.get("result").unwrap_or(value);
        if (result["success"] == false
            || result["is_error"] == true
            || result["projection"]["status"]
                .as_str()
                .is_some_and(|status| {
                    matches!(status, "failed" | "error" | "cancelled" | "interrupted")
                }))
            && (!result["error"].is_null() || output.failure.is_none())
        {
            output.report_failure(&result["error"], "ZCode reported a failure");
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

pub fn execution_steps(kind: &str, value: &Value) -> Vec<ExecutionStep> {
    let payload = &value["payload"];
    match kind {
        "tool.updated" => return tool_step(payload).into_iter().collect(),
        "model.streaming"
            if matches!(
                payload["kind"].as_str(),
                Some("text_start" | "text_delta" | "text_end")
            ) =>
        {
            let id = payload["assistantMessageId"]
                .as_str()
                .or_else(|| payload["partId"].as_str());
            return vec![super::execution_step(
                id,
                "Response text",
                ExecutionStepState::Information,
                Some(ExecutionStepKind::Message),
                super::first_nonblank([&payload["text"], &payload["delta"]]),
            )];
        }
        "message.upserted" => {
            return vec![super::execution_step(
                None,
                "Message updated",
                ExecutionStepState::Information,
                Some(ExecutionStepKind::Message),
                super::first_nonblank([&payload["content"], &payload["text"]]),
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
