use super::{
    EvidencePolicy, ParsedOutput, TurnEvidence, UnconfirmedExecution, effort_values,
    invalid_mcp_config, mcp_conflict,
};
use crate::process::model_query::text_query;
use pivor_core::{ApiError, CliConfig, PermissionMode, StartTaskRequest, TaskRecord, TaskState};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    str::FromStr,
};
use tokio::process::Command;
use yaml_edit::YamlFile;

const SKILL_TEMPLATE: &str = include_str!("SKILL.md");
const SKILL_VERSION: &str = "1.5.0";

pub const READ_ONLY_RESTRICTION: &str = "Hermes CLI does not support read-only mode";
pub const UNCONFIRMED_EXECUTION: UnconfirmedExecution = UnconfirmedExecution {
    disconnect_message: "The Hermes CLI connection ended. The gateway task may still be running. Check the session in Hermes and use /stop if needed",
    resume_message: "Hermes gateway task completion is unconfirmed. Check the session in Hermes before attempting to resume",
};

pub(super) async fn query_models(
    command: Command,
) -> Result<pivor_core::CliModelCatalog, ApiError> {
    let help = text_query(command, &["--help"]).await?;
    let help = help.split_whitespace().collect::<Vec<_>>().join(" ");
    let reasoning_efforts = help
        .split_once("Reasoning effort for this invocation:")
        .and_then(|(_, text)| text.split_once('.'))
        .map(|(range, _)| effort_values(range))
        .unwrap_or_default();
    let reasoning_override = !reasoning_efforts.is_empty();
    Ok(pivor_core::CliModelCatalog {
        cli_id: pivor_core::CliId::Hermes,
        models: Vec::new(),
        default_model: None,
        reasoning_override,
        reasoning_efforts,
        model_override: true,
        model_list_supported: false,
        detail: if reasoning_override {
            "This Hermes version cannot list models non-interactively. Enter a model ID. The CLI help lists general effort levels"
        } else {
            "This Hermes version cannot list models non-interactively. Enter a model ID. The CLI help lists no queryable effort levels, so use the CLI settings"
        }.into(),
    })
}

pub fn configure_command(
    command: &mut Command,
    config: &CliConfig,
    request: &StartTaskRequest,
    session_id: Option<&str>,
    home: Option<&Path>,
) -> Result<(), ApiError> {
    if config.permission == PermissionMode::ReadOnly {
        return Err(ApiError::new(
            "unsupported_permission",
            format!(
                "{READ_ONLY_RESTRICTION}. Allow edits to run tasks with the permissions configured in Hermes"
            ),
        ));
    }
    command
        .args(["chat", "--oneshot", "--format", "stream-json", "--in"])
        .arg(&request.cwd);
    let home = home.ok_or_else(|| {
        ApiError::new(
            "client_home_unavailable",
            "Could not locate the Hermes configuration directory",
        )
    })?;
    if home
        .parent()
        .and_then(Path::file_name)
        .is_none_or(|name| name != "profiles")
    {
        command.args(["--profile", "default"]);
    }
    if let Some(effort) = request.reasoning_effort.as_deref() {
        command.args(["--reasoning", effort]);
    }
    if let Some(model) = config
        .model
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        command.args(["--model", model]);
    }
    if let Some(session_id) = session_id {
        command.args(["--resume", session_id]);
    }
    command.arg(format!("--query={}", request.prompt));
    Ok(())
}

pub fn ingest_output(output: &mut ParsedOutput, kind: &str, value: &Value) {
    if (kind == "system" && value["subtype"] == "init") || kind == "result" {
        output.set_session_id(value["session_id"].as_str());
        output.set_resolved_model(value["model"].as_str());
        output.set_resolved_reasoning_effort(super::first_nonblank([
            &value["reasoning_effort"],
            &value["reasoning"],
        ]));
    }
    if kind == "text"
        && let Some(text) = value["text"].as_str()
    {
        output.append_delta(text);
    }
    if kind == "result" {
        output.completed = true;
        output.execution_unconfirmed |=
            !matches!(value["exit_code"].as_i64(), Some(0 | 1)) || !value["text"].is_string();
        if value["exit_code"].as_i64() != Some(0)
            || !value["text"].is_string()
            || value.get("error").is_some_and(|error| !error.is_null())
        {
            output.report_failure(
                &value["error"],
                "Hermes did not report a valid successful final state",
            );
        }
        if let Some(text) = value["text"].as_str() {
            if output.failure.is_none() && !output.execution_unconfirmed {
                output.replace_final_answer(text);
            } else {
                output.replace_answer(text);
            }
        }
    }
}

pub fn execution_steps(kind: &str, value: &Value) -> Vec<pivor_core::ExecutionStep> {
    use pivor_core::{ExecutionStepKind, ExecutionStepState};
    let (title, state) = match kind {
        "text" => ("Response text", ExecutionStepState::Information),
        "result" => (
            "Agent reported a result",
            if value["exit_code"] == 0 {
                ExecutionStepState::Completed
            } else {
                ExecutionStepState::Failed
            },
        ),
        _ => return Vec::new(),
    };
    vec![super::execution_step(
        None,
        title,
        state,
        Some(ExecutionStepKind::Message),
        value["text"].as_str(),
    )]
}

pub(super) fn handoff_evidence(task: &TaskRecord, policy: &EvidencePolicy) -> TurnEvidence {
    let confirmed = task.state == TaskState::Succeeded && task.exit_code == Some(0);
    super::turn_evidence(
        task,
        policy,
        super::output_answer(task, policy, confirmed),
        Vec::new(),
        super::task_diagnostic(task).into_iter().collect(),
        false,
    )
}

pub(super) const DIRECTORIES: super::DirectoryRule =
    super::DirectoryRule::Managed("HERMES_HOME", ".hermes");

pub fn mcp_config_path(home: &Path) -> PathBuf {
    home.join("config.yaml")
}

pub fn plugin_files(home: &Path) -> Vec<super::PluginFile> {
    let compact_template = SKILL_TEMPLATE
        .lines()
        .find_map(|line| line.strip_prefix("description: "))
        .filter(|description| description.chars().count() > 60)
        .map(|description| {
            SKILL_TEMPLATE.replacen(
                description,
                "Delegate to named Agents or local CLIs via Pivor MCP.",
                1,
            )
        });
    vec![super::PluginFile::delegation_skill(
        home.join("skills/pivor/SKILL.md"),
        compact_template.as_deref().unwrap_or(SKILL_TEMPLATE),
        SKILL_VERSION,
        true,
    )]
}

pub fn configured_mcp_command(bytes: &[u8]) -> Option<String> {
    let doc: serde_yaml_ng::Value = serde_yaml_ng::from_slice(bytes).ok()?;
    doc["mcp_servers"]["pivor"]["command"]
        .as_str()
        .map(str::to_owned)
}

pub fn merge_mcp_config(
    bytes: &[u8],
    server: &Value,
    replace: bool,
) -> Result<(Vec<u8>, bool), ApiError> {
    let text = if bytes.is_empty() {
        "{}\n"
    } else {
        std::str::from_utf8(bytes).map_err(|_| invalid_mcp_config())?
    };
    let document: serde_yaml_ng::Value =
        serde_yaml_ng::from_str(text).map_err(|_| invalid_mcp_config())?;
    let root = document.as_mapping().ok_or_else(invalid_mcp_config)?;
    let desired = serde_yaml_ng::to_value(server).map_err(crate::internal)?;
    if let Some(servers) = root.get("mcp_servers") {
        let servers = servers.as_mapping().ok_or_else(invalid_mcp_config)?;
        if let Some(current) = servers.get("pivor") {
            let mut current = current.clone();
            if current["enabled"] == true
                && let Some(mapping) = current.as_mapping_mut()
            {
                mapping.remove("enabled");
            }
            if current == desired {
                return Ok((bytes.to_vec(), false));
            }
            if !replace {
                return Err(mcp_conflict());
            }
        }
    }
    let file = YamlFile::from_str(text).map_err(|_| invalid_mcp_config())?;
    let documents: Vec<_> = file.documents().collect();
    if documents.len() != 1 {
        return Err(invalid_mcp_config());
    }
    let mapping = documents[0].as_mapping().ok_or_else(invalid_mcp_config)?;
    let addition = yaml_edit::Document::from_str(
        &serde_yaml_ng::to_string(&desired).map_err(crate::internal)?,
    )
    .map_err(|_| invalid_mcp_config())?;
    if !mapping.contains_key("mcp_servers") {
        mapping.set(
            "mcp_servers",
            yaml_edit::Document::from_str("{}")
                .map_err(|_| invalid_mcp_config())?
                .as_mapping()
                .ok_or_else(invalid_mcp_config)?,
        );
    }
    mapping
        .get_mapping("mcp_servers")
        .ok_or_else(invalid_mcp_config)?
        .set(
            "pivor",
            addition.as_mapping().ok_or_else(invalid_mcp_config)?,
        );
    Ok((file.to_string().into_bytes(), true))
}

#[cfg(test)]
mod tests;
