use super::{invalid_mcp_config, mcp_conflict};
use crate::{clis::ParsedOutput, executables::ExecutableEnvironment};
use pivor_core::{
    ApiError, CliConfig, CliId, CliModel, CliModelCatalog, ExecutionStep, ExecutionStepState,
    PermissionMode, StartTaskRequest,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tokio::process::Command;

const SKILL_VERSION: &str = "5";
const SKILL_TEMPLATE: &str = include_str!("SKILL.md");

pub fn executable_candidates(home: Option<&Path>) -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        home.map(|home| {
            bundled_executable_candidates(
                &home.join("Library/Application Support/Claude/claude-code"),
            )
        })
        .unwrap_or_default()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = home;
        Vec::new()
    }
}

#[cfg(any(target_os = "macos", test))]
fn bundled_executable_candidates(directory: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut versions: Vec<_> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            let version = semver::Version::parse(name.strip_prefix('v').unwrap_or(name)).ok()?;
            entry.path().is_dir().then_some((version, entry.path()))
        })
        .collect();
    versions
        .sort_by(|(a, path_a), (b, path_b)| b.cmp_precedence(a).then_with(|| path_b.cmp(path_a)));
    versions
        .into_iter()
        .flat_map(|(_, path)| {
            [
                path.join("claude.app/Contents/MacOS/claude"),
                path.join("claude"),
            ]
        })
        .filter(|path| {
            std::fs::symlink_metadata(path)
                .is_ok_and(|metadata| metadata.is_file() || metadata.is_symlink())
        })
        .collect()
}

pub async fn query_models(
    mut command: Command,
    mut help: Command,
) -> Result<CliModelCatalog, ApiError> {
    command.env_remove("CLAUDECODE");
    help.env_remove("CLAUDECODE");
    let help = crate::models::text_query(help, &["--help"]).await?;
    let fallback = model_catalog(&help);
    if ![
        "--input-format",
        "--strict-mcp-config",
        "--setting-sources",
        "--settings",
        "--disable-slash-commands",
        "--no-session-persistence",
    ]
    .iter()
    .all(|flag| help.split_whitespace().any(|word| word == *flag))
    {
        return Ok(fallback);
    }
    command.args([
        "--print",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--strict-mcp-config",
        "--mcp-config",
        "{\"mcpServers\":{}}",
        "--disable-slash-commands",
        "--setting-sources",
        "",
        "--settings",
        "{\"disableAllHooks\":true}",
        "--no-session-persistence",
    ]);
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(8),
        crate::models::stream_query(command, CliId::Claude),
    )
    .await;
    Ok(match result {
        Ok(Ok(catalog)) => catalog,
        _ => fallback,
    })
}

pub async fn query_stream_models(
    rpc: &mut crate::models::ModelRpc,
) -> Result<CliModelCatalog, ApiError> {
    let message = rpc.exchange(
        json!({"type":"control_request","request_id":"pivor-models","request":{"subtype":"initialize"}}),
        |value| value["type"] == "control_response" && value["response"]["request_id"] == "pivor-models",
    ).await?;
    let response = &message["response"];
    if response["subtype"] != "success" {
        return Err(crate::models::query_error(
            "Claude Code did not return a model catalog",
        ));
    }
    stream_model_catalog(&response["response"])
}

fn stream_model_catalog(response: &Value) -> Result<CliModelCatalog, ApiError> {
    let entries = response["models"]
        .as_array()
        .ok_or_else(|| crate::models::query_error("Claude Code model catalog is missing models"))?;
    let mut models = Vec::new();
    for entry in entries {
        let Some(id) = entry["value"]
            .as_str()
            .filter(|value| crate::models::valid_override(value))
        else {
            continue;
        };
        if models.iter().any(|model: &CliModel| model.id == id) {
            continue;
        }
        let reasoning_efforts = if entry["supportsEffort"] == false {
            Vec::new()
        } else {
            entry["supportedEffortLevels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|value| crate::models::valid_override(value))
                .map(str::to_owned)
                .collect()
        };
        models.push(CliModel {
            id: id.into(),
            name: entry["displayName"]
                .as_str()
                .filter(|name| !name.is_empty())
                .unwrap_or(id)
                .into(),
            reasoning_efforts,
            default_reasoning_effort: None,
        });
    }
    if models.is_empty() {
        return Err(crate::models::query_error(
            "Claude Code returned no available models",
        ));
    }
    let default_model = models
        .iter()
        .find(|model| model.id == "default")
        .map(|model| model.id.clone());
    let mut reasoning_efforts = Vec::new();
    for effort in models.iter().flat_map(|model| &model.reasoning_efforts) {
        if !reasoning_efforts.contains(effort) {
            reasoning_efforts.push(effort.clone());
        }
    }
    let reasoning_override = !reasoning_efforts.is_empty();
    Ok(CliModelCatalog {
        cli_id: CliId::Claude,
        models,
        default_model,
        reasoning_efforts,
        model_override: true,
        reasoning_override,
        model_list_supported: true,
        detail: "Models and per-model effort levels reported by Claude Code initialization without sending a prompt".into(),
    })
}

fn model_catalog(help: &str) -> CliModelCatalog {
    let section = help
        .lines()
        .map(str::trim)
        .skip_while(|line| !line.starts_with("--effort ") && !line.starts_with("--effort="))
        .enumerate()
        .take_while(|(index, line)| *index == 0 || !line.starts_with('-'))
        .map(|(_, line)| line)
        .collect::<Vec<_>>()
        .join(" ");
    let reasoning_efforts = section
        .split('(')
        .skip(1)
        .filter_map(|text| text.split_once(')').map(|(range, _)| range))
        .find(|range| range.contains(',') || range.contains('|'))
        .map(|range| {
            crate::models::effort_values(range.trim().strip_prefix("choices:").unwrap_or(range))
        })
        .unwrap_or_default();
    CliModelCatalog {
        cli_id: CliId::Claude,
        models: Vec::new(),
        default_model: None,
        model_override: true,
        reasoning_override: !reasoning_efforts.is_empty(),
        reasoning_efforts,
        model_list_supported: false,
        detail: "The Claude Code model catalog is unavailable. Enter a model ID or alias such as sonnet or opus. Effort levels come from the CLI help".into(),
    }
}

pub async fn check_output_schema(
    executable: &Path,
    environment: &ExecutableEnvironment,
) -> Result<(), ApiError> {
    let help = environment
        .help_output(pivor_core::CliId::Claude, executable, &["--help"])
        .await
        .map_err(|reason| {
            ApiError::new(
                "unsupported_capability",
                format!("Could not check whether Claude Code supports --json-schema: {reason}"),
            )
        })?;
    if !help.split_whitespace().any(|part| part == "--json-schema") {
        return Err(ApiError::new(
            "unsupported_capability",
            "This version of Claude Code does not support --json-schema",
        ));
    }
    Ok(())
}

pub(super) fn native_mode(permission: PermissionMode) -> &'static str {
    match permission {
        PermissionMode::ReadOnly => "plan",
        PermissionMode::AllowEdits => "acceptEdits",
    }
}

pub fn configure_command(
    command: &mut Command,
    config: &CliConfig,
    request: &StartTaskRequest,
    session_id: Option<&str>,
) -> Result<(), ApiError> {
    command.args([
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--permission-prompts",
        "none",
        "--permission-mode",
        native_mode(config.permission),
    ]);
    if let Some(model) = config
        .model
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        command.args(["--model", model]);
    }
    if let Some(effort) = request
        .reasoning_effort
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        command.args(["--effort", effort]);
    }
    if let Some(schema) = &request.output_schema {
        command
            .arg("--json-schema")
            .arg(serde_json::to_string(schema).map_err(crate::internal)?);
    }
    if let Some(session_id) = session_id {
        command.args(["--resume", session_id]);
    }
    command
        .arg("--")
        .arg(&request.prompt)
        .env_remove("CLAUDECODE");
    Ok(())
}

pub fn ingest_output(output: &mut ParsedOutput, kind: &str, value: &Value) {
    let init = kind == "system" && value["subtype"] == "init";
    if init || kind == "result" {
        output.set_session_id(value["session_id"].as_str());
    }
    if init {
        output.set_resolved_model(value["model"].as_str());
        output.set_resolved_reasoning_effort(super::first_nonblank([
            &value["effort"],
            &value["reasoning_effort"],
        ]));
    }
    if kind == "assistant" {
        output.set_resolved_model(value["message"]["model"].as_str());
    }
    if kind == "assistant"
        && let Some(content) = value["message"]["content"].as_array()
    {
        for block in content {
            if block["type"] == "text"
                && let Some(text) = block["text"].as_str()
            {
                output.append_answer(text);
            }
        }
    }
    if kind == "result" {
        if output.resolved_model.is_none() && !output.set_resolved_model(value["model"].as_str()) {
            let model = value["modelUsage"]
                .as_object()
                .filter(|usage| usage.len() == 1)
                .and_then(|usage| usage.keys().next());
            output.set_resolved_model(model.map(String::as_str));
        }
        output.completed = true;
        if value["is_error"] == true
            || value["subtype"]
                .as_str()
                .is_some_and(|subtype| subtype != "success")
        {
            let error = ["error", "errors", "result"]
                .into_iter()
                .filter_map(|key| value.get(key))
                .find(|value| crate::task_failure::has_description(value))
                .unwrap_or(&Value::Null);
            output.report_failure(
                error,
                &format!(
                    "Claude Code reported a failure ({})",
                    value["subtype"].as_str().unwrap_or("error")
                ),
            );
        }
        if output.output_schema
            && let Some(structured) = value
                .get("structured_output")
                .filter(|value| !value.is_null())
        {
            output.replace_final_answer(&structured.to_string());
        } else if let Some(text) = value["result"].as_str() {
            output.replace_final_answer(text);
        }
    }
}

pub fn execution_steps(kind: &str, value: &Value) -> Vec<ExecutionStep> {
    value["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|block| match (kind, block["type"].as_str()) {
            ("assistant", Some("tool_use")) => Some(super::execution_step(
                block["id"].as_str(),
                format!(
                    "Call tool: {}",
                    block["name"].as_str().unwrap_or("Unnamed tool")
                ),
                ExecutionStepState::Running,
            )),
            ("assistant", Some("text")) => Some(super::execution_step(
                None,
                "Response text",
                ExecutionStepState::Information,
            )),
            ("user", Some("tool_result")) => Some(super::execution_step(
                block["tool_use_id"].as_str(),
                "Tool result",
                if block["is_error"] == true {
                    ExecutionStepState::Failed
                } else {
                    ExecutionStepState::Completed
                },
            )),
            _ => None,
        })
        .take(16)
        .collect()
}

pub(super) const DIRECTORIES: super::DirectoryRule =
    super::DirectoryRule::Native(Some("CLAUDE_CONFIG_DIR"));

pub fn mcp_config_path(home: &Path) -> PathBuf {
    home.join(".claude.json")
}

pub fn plugin_files(home: &Path) -> Vec<super::PluginFile> {
    vec![super::PluginFile::delegation_skill(
        home.join(".claude/skills/pivor/SKILL.md"),
        SKILL_TEMPLATE,
        SKILL_VERSION,
        true,
    )]
}

pub fn configured_mcp_command(bytes: &[u8]) -> Option<String> {
    let doc: Value = serde_json::from_slice(bytes).ok()?;
    doc["mcpServers"]["pivor"]["command"]
        .as_str()
        .map(str::to_owned)
}

pub fn merge_mcp_config(
    bytes: &[u8],
    server: &Value,
    replace: bool,
) -> Result<(Vec<u8>, bool), ApiError> {
    let mut desired = server.clone();
    desired
        .as_object_mut()
        .ok_or_else(invalid_mcp_config)?
        .insert("type".into(), json!("stdio"));
    let document: Value = if bytes.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(bytes).map_err(|_| invalid_mcp_config())?
    };
    if let Some(current) = document
        .get("mcpServers")
        .and_then(|servers| servers.get("pivor"))
    {
        let mut normalized = current.clone();
        if let Some(object) = normalized.as_object_mut() {
            object.entry("type").or_insert_with(|| json!("stdio"));
        }
        if normalized == desired {
            return Ok((bytes.to_vec(), false));
        }
        if !replace {
            return Err(mcp_conflict());
        }
    }
    super::merge_json_mcp_config(bytes, &desired, replace, &["mcpServers"], "pivor", None)
}

#[cfg(test)]
mod tests;
