use super::{EvidencePolicy, TurnEvidence, invalid_mcp_config, mcp_conflict};
use crate::clis::{ParsedOutput, ResolvedSettings};
use crate::executables::ExecutableEnvironment;
use crate::files::RuntimeFileKind;
use pivor_core::{ApiError, CliConfig, PermissionMode, StartTaskRequest, TaskRecord, TaskState};
use serde_json::json;
use serde_yaml_ng::Value;
use std::{
    path::{Path, PathBuf},
    str::FromStr,
};
use tokio::process::Command;
use yaml_edit::{Document, Mapping, YamlFile};

const ENTRY_ID: &str = "pivor-mcp";
const SERVER_PLUGIN: &str = "@deepseek-ai/dsh-mcp-client";
const LEGACY_SERVER_PLUGIN: &str = "@deepseek-ai/dsh-mcp-manager/server";
const PLUGIN_VERSION: &str = env!("CARGO_PKG_VERSION");
const SKILL_TEMPLATE: &str = include_str!("SKILL.md");
const MODEL_ENTRIES: [&str; 7] = [
    "agent-default-model",
    "llm-deepseek",
    "llm-deepseek-account",
    "llm-pi-ai",
    "credentials",
    "authorization",
    "deepseek-account",
];

pub async fn write_runtime_config(
    data_dir: &Path,
    executable: &Path,
    environment: &ExecutableEnvironment,
    cwd: &Path,
) -> Result<(tempfile::TempPath, ResolvedSettings), ApiError> {
    let web = export_configuration(executable, environment, cwd, "web").await?;
    let headless = export_configuration(executable, environment, cwd, "headless").await?;
    let (contents, settings) = runtime_config(&web, &headless)?;
    let patch = RuntimeFileKind::ConfigurationPatch
        .write(data_dir, &contents)
        .map_err(crate::internal)?;
    Ok((patch, settings))
}

async fn export_configuration(
    executable: &Path,
    environment: &ExecutableEnvironment,
    cwd: &Path,
    profile: &str,
) -> Result<Vec<u8>, ApiError> {
    let (stdout, stderr) = environment
        .configuration_output(
            pivor_core::CliId::Deepseek,
            executable,
            &["--profile", profile, "--dump-config"],
            cwd,
        )
        .await
        .map_err(|reason| {
            runtime_error(format!(
                "Could not export Harness {profile} configuration: {reason}"
            ))
        })?;
    let diagnostics = String::from_utf8_lossy(&stderr);
    let configuration_diagnostics = diagnostics
        .lines()
        .filter(|line| {
            let line = line.trim_start();
            line.starts_with("dsh:") || line.starts_with("patch:")
        })
        .take(4)
        .collect::<Vec<_>>()
        .join("\n");
    if !configuration_diagnostics.is_empty() {
        return Err(runtime_error(format!(
            "Harness {profile} reported configuration diagnostics: {}. Check the profile with --dump-config in Harness",
            configuration_diagnostics
                .chars()
                .take(2048)
                .collect::<String>()
        )));
    }
    if !diagnostics.trim().is_empty() {
        crate::service_log::record(
            pivor_core::ServiceLogLevel::Warn,
            "service/deepseek",
            "Harness configuration export emitted runtime diagnostics",
            Some(format!(
                "profile={profile} | {}",
                diagnostics.chars().take(1024).collect::<String>()
            )),
        );
    }
    Ok(stdout)
}

fn runtime_error(message: impl Into<String>) -> ApiError {
    ApiError::new("deepseek_config_error", message)
}

fn runtime_config(web: &[u8], headless: &[u8]) -> Result<(Vec<u8>, ResolvedSettings), ApiError> {
    let invalid = || {
        runtime_error(
            "Invalid Harness configuration export. Check the Web and headless profiles in Harness",
        )
    };
    let web_values: Value = serde_yaml_ng::from_slice(web).map_err(|_| invalid())?;
    let headless_values: Value = serde_yaml_ng::from_slice(headless).map_err(|_| invalid())?;
    let web_values = web_values.as_sequence().ok_or_else(invalid)?;
    let headless_values = headless_values.as_sequence().ok_or_else(invalid)?;
    let web_document = Document::from_str(std::str::from_utf8(web).map_err(|_| invalid())?)
        .map_err(|_| invalid())?;
    let web_sequence = web_document.as_sequence().ok_or_else(invalid)?;
    let result = Document::from_str("[]\n").map_err(|_| invalid())?;
    let sequence = result.as_sequence().ok_or_else(invalid)?;
    let mut settings = ResolvedSettings::default();
    for id in MODEL_ENTRIES {
        let matches = web_values
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry["id"].as_str() == Some(id))
            .collect::<Vec<_>>();
        let targets = headless_values
            .iter()
            .filter(|entry| entry["id"].as_str() == Some(id))
            .collect::<Vec<_>>();
        let ([(index, source)], [target]) = (matches.as_slice(), targets.as_slice()) else {
            return Err(runtime_error(format!(
                "Harness must export exactly one {id} entry in both Web and headless profiles"
            )));
        };
        if source["name"].as_str().is_none() || source["name"] != target["name"] {
            return Err(runtime_error(format!(
                "Harness Web and headless use different plugins for {id}. Align their model provider plugins in Harness"
            )));
        }
        if id == "agent-default-model" {
            for key in ["provider", "model"] {
                if source["config"][key]
                    .as_str()
                    .is_none_or(|value| value.trim().is_empty())
                {
                    return Err(runtime_error(format!(
                        "Select a default {key} in Harness Web settings before starting a task"
                    )));
                }
            }
            if source["disabled"].as_bool() == Some(true) {
                return Err(runtime_error(
                    "The Harness Web default model plugin is disabled",
                ));
            }
            let config = &source["config"];
            let effort = ["reasoningEffort", "reasoning_effort"]
                .into_iter()
                .filter_map(|key| config[key].as_str())
                .find(|value| !value.trim().is_empty());
            settings = ResolvedSettings::new(config["model"].as_str(), effort);
        }
        let node = web_sequence.get(*index).ok_or_else(invalid)?;
        let mapping = node.as_mapping().ok_or_else(invalid)?;
        if source.get("config").is_none() {
            mapping.set(
                "config",
                Document::from_str("{}\n")
                    .map_err(|_| invalid())?
                    .as_mapping()
                    .ok_or_else(invalid)?,
            );
        }
        if matches!(id, "credentials" | "authorization" | "deepseek-account")
            || source.get("disabled").is_none()
        {
            mapping.set("disabled", false);
        }
        sequence.push(mapping);
    }
    Ok((result.to_string().into_bytes(), settings))
}

pub(super) fn native_mode(permission: PermissionMode) -> &'static str {
    match permission {
        PermissionMode::ReadOnly => "read-only",
        PermissionMode::AllowEdits => "workspace-write",
    }
}

pub fn configure_command(
    command: &mut Command,
    config: &CliConfig,
    request: &StartTaskRequest,
    session_id: Option<&str>,
    runtime_config: &Path,
) -> Result<(), ApiError> {
    if config
        .model
        .as_deref()
        .is_some_and(|model| !model.trim().is_empty())
    {
        return Err(ApiError::new(
            "unsupported_model_override",
            "DeepSeek Harness CLI does not support --model. Select the default provider and model in Harness Web settings",
        ));
    }
    command
        .args(["--profile", "headless", "--patch"])
        .arg(runtime_config)
        .args(["--json", "--permission-mode"])
        .arg(native_mode(config.permission))
        .args(["--approval-policy", "never"]);
    if let Some(session_id) = session_id {
        command.args(["--session-id", session_id]);
    }
    command.arg("--").arg(&request.prompt);
    Ok(())
}

pub fn ingest_output(output: &mut ParsedOutput, kind: &str, value: &serde_json::Value) {
    output.set_resolved_model(value["model"].as_str());
    output.set_resolved_reasoning_effort(super::first_nonblank([
        &value["reasoningEffort"],
        &value["reasoning_effort"],
    ]));
    if matches!(kind, "session" | "final") {
        output.set_session_id(value["sessionId"].as_str());
    }
    if kind == "text"
        && let Some(text) = value["text"].as_str()
    {
        output.append_answer(text);
    }
    if kind == "error" {
        output.report_failure(value, "DeepSeek Harness failed");
    }
    if kind == "final" {
        output.completed = true;
        if (value["reason"]["kind"] != "completed" || !value["text"].is_string())
            && (!value["reason"]["error"].is_null() || output.failure.is_none())
        {
            output.report_failure(
                &value["reason"]["error"],
                "DeepSeek Harness did not report a successful final state",
            );
        }
        if let Some(text) = value["text"].as_str() {
            let truncated = output.truncated;
            output.replace_final_answer(text);
            output.truncated |= truncated;
        }
    }
    output.truncated |= value["truncated"] == true;
}

pub(super) const DIRECTORIES: super::DirectoryRule =
    super::DirectoryRule::Profile("DSH_HOME", ".dsh");

pub fn mcp_config_path(home: &Path) -> PathBuf {
    home.join("profiles/web/cordis.patch.yml")
}

pub fn plugin_files(home: &Path) -> Vec<super::PluginFile> {
    vec![super::PluginFile::delegation_skill(
        home.join("skills/pivor/SKILL.md"),
        SKILL_TEMPLATE,
        PLUGIN_VERSION,
        false,
    )]
}

pub fn execution_steps(kind: &str, value: &serde_json::Value) -> Vec<pivor_core::ExecutionStep> {
    use pivor_core::{ExecutionStepKind, ExecutionStepState};
    let id = value["callId"].as_str();
    let step = match kind {
        "tool_call" => super::tool_call_step(
            id,
            value["tool"].as_str(),
            ExecutionStepState::Running,
            [&value["args"], &value["input"], &value["arguments"]],
        ),
        "tool_result" => super::tool_result_step(id, !value["error"].is_null()),
        "text" => super::execution_step(
            id,
            "Response text",
            ExecutionStepState::Information,
            Some(ExecutionStepKind::Message),
            value["text"].as_str(),
        ),
        _ => return Vec::new(),
    };
    vec![step]
}

pub(super) fn handoff_evidence(task: &TaskRecord, policy: &EvidencePolicy) -> TurnEvidence {
    let steps = super::evidence_steps(task, |event| {
        matches!(event.kind.as_str(), "tool_call" | "tool_result")
    });
    let diagnostic = super::task_diagnostic(task).filter(|diagnostic| {
        let message = &diagnostic.message;
        !message.contains("configuration export")
            && !message.contains("reported configuration diagnostics:")
            && !message.starts_with("Could not export Harness ")
            && !message.starts_with("patch:")
            && !(message.starts_with("dsh:") && message.contains("patch:"))
    });
    super::turn_evidence(
        task,
        policy,
        super::output_answer(task, policy, task.state == TaskState::Succeeded),
        super::action_evidence(steps, true),
        diagnostic.into_iter().collect(),
        true,
    )
}

pub fn configured_mcp_command(bytes: &[u8]) -> Option<String> {
    fn find(entries: &[Value]) -> Option<&str> {
        entries.iter().find_map(|entry| {
            let config = &entry["config"];
            if entry["id"].as_str() == Some(ENTRY_ID)
                || config["serverName"].as_str() == Some("pivor")
            {
                return config["command"].as_str();
            }
            config["servers"]["pivor"]["command"]
                .as_str()
                .or_else(|| find(entry["insert"].as_sequence()?))
        })
    }
    let doc: Value = serde_yaml_ng::from_slice(bytes).ok()?;
    find(doc.as_sequence()?).map(str::to_owned)
}

pub fn merge_mcp_config(
    bytes: &[u8],
    server: &serde_json::Value,
    replace: bool,
) -> Result<(Vec<u8>, bool), ApiError> {
    let document = if bytes.is_empty() {
        Value::Sequence(Vec::new())
    } else {
        serde_yaml_ng::from_slice(bytes).map_err(|_| invalid_mcp_config())?
    };
    let patches = document.as_sequence().ok_or_else(invalid_mcp_config)?;
    if patches.iter().any(|patch| !patch.is_mapping()) {
        return Err(invalid_mcp_config());
    }
    let desired = serde_yaml_ng::to_value(json!({
        "serverName": "pivor",
        "transport": "stdio",
        "command": server["command"],
        "args": server["args"],
    }))
    .map_err(crate::internal)?;
    let text = if bytes.is_empty() {
        "[]\n"
    } else {
        std::str::from_utf8(bytes).map_err(|_| invalid_mcp_config())?
    };
    let file = YamlFile::from_str(text).map_err(|_| invalid_mcp_config())?;
    let documents: Vec<_> = file.documents().collect();
    if documents.len() != 1 {
        return Err(invalid_mcp_config());
    }
    let sequence = documents[0].as_sequence().ok_or_else(invalid_mcp_config)?;
    if sequence.len() != patches.len() {
        return Err(invalid_mcp_config());
    }
    let mut matches = Vec::new();
    for (patch, node) in patches.iter().zip(sequence.values()) {
        find_servers(
            patch,
            node.as_mapping().cloned().ok_or_else(invalid_mcp_config)?,
            &mut matches,
        )?;
    }
    if matches.len() > 1 {
        return Err(ApiError::new(
            "invalid_config",
            "The Harness Web profile contains multiple pivor services. Resolve the duplicates in Harness first",
        ));
    }
    if let Some((entry, tree, row)) = matches.pop() {
        if row
            && !matches!(
                entry["name"].as_str(),
                Some(SERVER_PLUGIN | LEGACY_SERVER_PLUGIN)
            )
        {
            return Err(invalid_mcp_config());
        }
        let mut desired = desired;
        if !row {
            desired
                .as_mapping_mut()
                .ok_or_else(invalid_mcp_config)?
                .remove(Value::String("serverName".into()));
        }
        let same = if row {
            entry["name"].as_str() == Some(SERVER_PLUGIN)
                && entry["config"] == desired
                && entry["disabled"].as_bool().is_none_or(|disabled| !disabled)
        } else {
            entry == desired
        };
        if same {
            return Ok((bytes.to_vec(), false));
        }
        if !replace {
            if row && entry["name"].as_str() == Some(LEGACY_SERVER_PLUGIN) {
                return Err(ApiError::new(
                    "mcp_conflict",
                    "Found the legacy @deepseek-ai/dsh-mcp-manager/server plugin. Confirm replacement to upgrade to @deepseek-ai/dsh-mcp-client",
                ));
            }
            return Err(mcp_conflict());
        }
        let replacement =
            Document::from_str(&serde_yaml_ng::to_string(&desired).map_err(crate::internal)?)
                .map_err(|_| invalid_mcp_config())?;
        tree.set(
            if row { "config" } else { "pivor" },
            replacement.as_mapping().ok_or_else(invalid_mcp_config)?,
        );
        if row {
            tree.set("name", SERVER_PLUGIN);
            tree.remove("disabled");
        }
    } else {
        let addition = serde_yaml_ng::to_value(json!({
            "insert": [{
                "id": ENTRY_ID,
                "name": SERVER_PLUGIN,
                "config": desired,
            }],
        }))
        .map_err(crate::internal)?;
        let addition =
            Document::from_str(&serde_yaml_ng::to_string(&addition).map_err(crate::internal)?)
                .map_err(|_| invalid_mcp_config())?;
        sequence.push(addition.as_mapping().ok_or_else(invalid_mcp_config)?);
    }
    Ok((file.to_string().into_bytes(), true))
}

fn find_servers(
    patch: &Value,
    tree: Mapping,
    matches: &mut Vec<(Value, Mapping, bool)>,
) -> Result<(), ApiError> {
    if patch["id"].as_str() == Some(ENTRY_ID)
        || patch["config"]["serverName"].as_str() == Some("pivor")
    {
        matches.push((patch.clone(), tree, true));
        return Ok(());
    }
    if patch["config"]["servers"].get("pivor").is_some() {
        let servers = tree
            .get_mapping("config")
            .and_then(|config| config.get_mapping("servers"))
            .ok_or_else(invalid_mcp_config)?;
        matches.push((patch["config"]["servers"]["pivor"].clone(), servers, false));
        return Ok(());
    }
    if let Some(insert) = patch.get("insert") {
        let values = insert.as_sequence().ok_or_else(invalid_mcp_config)?;
        let nodes = tree.get_sequence("insert").ok_or_else(invalid_mcp_config)?;
        if nodes.len() != values.len() {
            return Err(invalid_mcp_config());
        }
        for (entry, node) in values.iter().zip(nodes.values()) {
            if !entry.is_mapping() {
                return Err(invalid_mcp_config());
            }
            find_servers(
                entry,
                node.as_mapping().cloned().ok_or_else(invalid_mcp_config)?,
                matches,
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
