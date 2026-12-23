mod approval;
pub(super) mod bundled;
mod rollout;
use super::{
    AnswerKind, EvidencePolicy, ParsedOutput, TurnEvidence, invalid_mcp_config, mcp_conflict,
};
use crate::{
    executables::ExecutableEnvironment,
    process::model_query::{ModelRpc, query_error, stream_query},
};
pub(super) use approval::{Codex, interactive_command};
use pivor_core::{
    ApiError, CliConfig, CliId, CliModel, CliModelCatalog, PermissionMode, StartTaskRequest,
    TaskRecord, TaskState,
};
pub(crate) use rollout::RolloutLookup;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tokio::process::Command;
use toml_edit::{DocumentMut, Item, Table, value};

const SKILL_VERSION: &str = "6";
const SKILL_TEMPLATE: &str = include_str!("SKILL.md");

pub async fn check_output_schema(
    executable: &Path,
    environment: &ExecutableEnvironment,
    resume: bool,
) -> Result<(), ApiError> {
    let subcommand = if resume { "exec resume" } else { "exec" };
    let args: &[&str] = if resume {
        &["exec", "resume", "--help"]
    } else {
        &["exec", "--help"]
    };
    let help = environment
        .help_output(pivor_core::CliId::Codex, executable, args)
        .await
        .map_err(|reason| {
            ApiError::new(
                "unsupported_capability",
                format!(
                    "Could not check whether Codex {subcommand} supports --output-schema: {reason}"
                ),
            )
        })?;
    if !help.lines().any(|line| {
        let option = line.trim_start().split("  ").next().unwrap_or_default();
        option.starts_with('-')
            && option
                .split(|character: char| {
                    character.is_whitespace() || matches!(character, '=' | ',')
                })
                .any(|part| part == "--output-schema")
    }) {
        return Err(ApiError::new(
            "unsupported_capability",
            format!("This version of Codex {subcommand} does not support --output-schema"),
        ));
    }
    Ok(())
}

pub(super) async fn query_models(mut command: Command) -> Result<CliModelCatalog, ApiError> {
    command.arg("app-server");
    stream_query(command, query_server_models).await
}

async fn query_server_models(rpc: &mut ModelRpc) -> Result<CliModelCatalog, ApiError> {
    request(
        rpc,
        "initialize",
        json!({"clientInfo":{"name":"pivor","version":env!("CARGO_PKG_VERSION")}}),
    )
    .await?;
    rpc.send(json!({"method":"initialized","params":{}}))
        .await?;
    let mut models = Vec::new();
    let mut default_model = None;
    let mut cursor = None::<String>;
    for page in 0..32 {
        let result = request(rpc, "model/list", json!({"cursor":cursor})).await?;
        let data = result["data"]
            .as_array()
            .ok_or_else(|| query_error("The Codex model catalog is missing data"))?;
        for item in data {
            let Some(id) = item["model"]
                .as_str()
                .filter(|value| crate::models::valid_override(value))
            else {
                continue;
            };
            if item["isDefault"].as_bool() == Some(true) {
                default_model = Some(id.to_owned())
            }
            models.push(CliModel {
                id: id.to_owned(),
                name: item["displayName"].as_str().unwrap_or(id).to_owned(),
                reasoning_efforts: item["supportedReasoningEfforts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|effort| effort["reasoningEffort"].as_str())
                    .filter(|value| crate::models::valid_override(value))
                    .map(str::to_owned)
                    .collect(),
                default_reasoning_effort: item["defaultReasoningEffort"]
                    .as_str()
                    .map(str::to_owned),
                reasoning_efforts_known: None,
            });
        }
        let next = result["nextCursor"].as_str().map(str::to_owned);
        if next.is_none() {
            break;
        }
        if next == cursor || page == 31 {
            return Err(query_error(
                "The Codex model catalog returned invalid pagination or too many pages",
            ));
        }
        cursor = next;
    }
    if let Ok(config) = request(rpc, "config/read", json!({"includeLayers":false})).await
        && let Some(model) = config["config"]["model"].as_str()
    {
        default_model = Some(model.to_owned())
    }
    let mut reasoning_efforts = Vec::new();
    for effort in models.iter().flat_map(|model| &model.reasoning_efforts) {
        if !reasoning_efforts.contains(effort) {
            reasoning_efforts.push(effort.clone())
        }
    }
    Ok(CliModelCatalog {
        cli_id: CliId::Codex,
        models,
        default_model,
        reasoning_efforts,
        model_override: true,
        reasoning_override: true,
        model_list_supported: true,
        detail: "Models come from Codex model/list. Reasoning effort levels depend on the selected model".into(),
    })
}

async fn request(rpc: &mut ModelRpc, method: &str, params: Value) -> Result<Value, ApiError> {
    let id = rpc.next_id();
    let value = rpc
        .exchange(
            json!({"id": id, "method": method, "params": params}),
            |value| value["id"] == id,
        )
        .await?;
    if let Some(error) = value.get("error") {
        return Err(query_error(
            error["message"]
                .as_str()
                .unwrap_or("The CLI does not support this query"),
        ));
    }
    value
        .get("result")
        .cloned()
        .ok_or_else(|| query_error("The CLI query response is missing result"))
}

pub(super) fn native_mode(permission: PermissionMode) -> &'static str {
    match permission {
        PermissionMode::ReadOnly => "read-only",
        PermissionMode::AllowEdits => "workspace-write",
    }
}

pub(super) fn sandbox_options(config: &CliConfig) -> (bool, &[String]) {
    match config.permission {
        PermissionMode::ReadOnly => (false, &[]),
        PermissionMode::AllowEdits => (
            config.codex_sandbox.network_access,
            &config.codex_sandbox.writable_roots,
        ),
    }
}

pub fn configure_command(
    command: &mut Command,
    config: &CliConfig,
    request: &StartTaskRequest,
    session_id: Option<&str>,
    output_schema: Option<&Path>,
) -> Result<(), ApiError> {
    command.args([
        "exec",
        "--json",
        "--color",
        "never",
        "--skip-git-repo-check",
    ]);
    if super::auto_review_enabled(config) {
        command.arg("--approve-for-me");
    } else {
        command.args([
            "-s",
            native_mode(config.permission),
            "-c",
            "approval_policy=\"never\"",
        ]);
        if session_id.is_some() {
            command.args(["-c", "approvals_reviewer=\"user\""]);
        }
    }
    let (network_access, writable_roots) = sandbox_options(config);
    command.args([
        "-c".to_owned(),
        format!("sandbox_workspace_write.network_access={network_access}"),
        "-c".to_owned(),
        format!(
            "sandbox_workspace_write.writable_roots={}",
            serde_json::to_string(writable_roots).map_err(crate::internal)?
        ),
    ]);
    if let Some(model) = config.model.as_deref().filter(|value| !value.is_empty()) {
        command.args(["--model", model]);
    }
    if let Some(effort) = request.reasoning_effort.as_deref() {
        command.args([
            "-c".to_owned(),
            format!(
                "model_reasoning_effort={}",
                serde_json::to_string(&effort).map_err(crate::internal)?
            ),
        ]);
    }
    if session_id.is_some() {
        command.arg("resume");
    }
    if let Some(path) = output_schema {
        command.arg("--output-schema").arg(path);
    }
    command.arg("--");
    if let Some(session_id) = session_id {
        command.arg(session_id);
    }
    command.arg(&request.prompt);
    Ok(())
}

pub fn ingest_output(output: &mut ParsedOutput, kind: &str, value: &Value) {
    let settings = if kind == "thread.started" {
        &value["thread"]
    } else {
        &value["turn"]
    };
    ingest_execution_settings(output, settings, value);
    if kind == "thread.started" {
        output.set_session_id(value["thread_id"].as_str());
    }
    if kind == "item.completed"
        && value["item"]["type"] == "agent_message"
        && let Some(text) = value["item"]["text"].as_str()
    {
        match value["item"]["phase"].as_str() {
            Some("final_answer") => output.append_final_answer(text),
            None if output.output_schema => output.append_schema_candidate(text),
            _ => output.append_answer(text),
        }
    }
    if kind == "turn.completed" {
        output.completed = true;
    }
    if kind == "turn.failed" {
        output.report_failure(&value["error"], "Codex failed");
    }
}

pub(super) fn handoff_evidence(task: &TaskRecord, policy: &EvidencePolicy) -> TurnEvidence {
    let confirmed = task.state == TaskState::Succeeded;
    let answer = if task.answer_span.is_none() {
        legacy_answer(task, policy, confirmed)
    } else {
        super::output_answer(task, policy, confirmed)
    };
    let steps = super::evidence_steps(task, |event| {
        matches!(
            event.kind.as_str(),
            "item.started" | "item.updated" | "item.completed" | "interactive"
        )
    });
    super::turn_evidence(
        task,
        policy,
        answer,
        super::action_evidence(steps, false),
        super::task_diagnostic(task).into_iter().collect(),
        true,
    )
}

fn legacy_answer(
    task: &TaskRecord,
    policy: &EvidencePolicy,
    confirmed: bool,
) -> Option<super::AnswerEvidence> {
    let mut commentary = false;
    let mut unphased = None;
    for event in task
        .events
        .iter()
        .rev()
        .filter(|event| event.kind == "item.completed")
    {
        let Ok(value) = serde_json::from_str::<Value>(&event.text) else {
            continue;
        };
        let item = &value["item"];
        if item["type"] != "agent_message" {
            continue;
        }
        match (item["phase"].as_str(), item["text"].as_str()) {
            (Some("final_answer"), Some(text)) => {
                return super::answer_evidence(
                    text,
                    super::explicit_answer_kind(task, confirmed),
                    false,
                    policy,
                );
            }
            (Some("commentary"), _) => commentary = true,
            (None, Some(text)) if unphased.is_none() => unphased = Some(text.to_owned()),
            _ => {}
        }
    }
    if commentary {
        return super::answer_evidence(
            unphased.as_deref()?,
            if confirmed {
                AnswerKind::Legacy
            } else {
                AnswerKind::Partial
            },
            false,
            policy,
        );
    }
    super::output_answer(task, policy, confirmed)
}

fn ingest_execution_settings(output: &mut ParsedOutput, primary: &Value, fallback: &Value) -> bool {
    let (model, effort) = execution_settings(primary, fallback);
    let model_changed = output.set_resolved_model(model);
    output.set_resolved_reasoning_effort(effort) || model_changed
}

fn execution_settings<'a>(
    primary: &'a Value,
    fallback: &'a Value,
) -> (Option<&'a str>, Option<&'a str>) {
    let values = [primary, fallback];
    (
        super::first_nonblank(values.map(|value| &value["model"])),
        super::first_nonblank(values.into_iter().flat_map(|value| {
            [
                &value["reasoningEffort"],
                &value["reasoning_effort"],
                &value["effort"],
            ]
        })),
    )
}
pub fn execution_steps(kind: &str, value: &Value) -> Vec<pivor_core::ExecutionStep> {
    use pivor_core::{ExecutionStepKind, ExecutionStepState};
    if !matches!(kind, "item.started" | "item.updated" | "item.completed") {
        return Vec::new();
    }
    let item = &value["item"];
    let id = item["id"].as_str();
    let exit_code = item["exit_code"].as_i64();
    let state = if matches!(item["status"].as_str(), Some("declined" | "failed"))
        || exit_code.is_some_and(|code| code != 0)
        || (item["type"] == "mcp_tool_call" && !item["error"].is_null())
    {
        ExecutionStepState::Failed
    } else if kind == "item.completed" {
        ExecutionStepState::Completed
    } else {
        ExecutionStepState::Running
    };
    let step = match item["type"].as_str() {
        Some("command_execution") => {
            let command = super::first_nonblank([&item["command"]])
                .map(display_command)
                .unwrap_or_else(|| "No command provided".into());
            let mut step =
                super::execution_step(id, command, state, Some(ExecutionStepKind::Command), None);
            step.exit_code = exit_code.and_then(|code| i32::try_from(code).ok());
            step
        }
        Some("file_change") => {
            let (title, detail) = file_change_summary(&item["changes"]);
            super::execution_step(
                id,
                title,
                state,
                Some(ExecutionStepKind::FileChange),
                detail.as_deref(),
            )
        }
        Some("mcp_tool_call") => mcp_tool_step(id, item, state),
        Some("web_search") => super::execution_step(
            id,
            "Searching the web",
            state,
            Some(ExecutionStepKind::Search),
            item["query"].as_str(),
        ),
        Some("agent_message") => super::execution_step(
            id,
            "Generating response",
            state,
            Some(ExecutionStepKind::Message),
            item["text"].as_str(),
        ),
        _ => return Vec::new(),
    };
    vec![step]
}

fn mcp_tool_step(
    id: Option<&str>,
    item: &Value,
    state: pivor_core::ExecutionStepState,
) -> pivor_core::ExecutionStep {
    super::execution_step(
        id,
        format!(
            "{} / {}",
            item["server"].as_str().unwrap_or("MCP"),
            item["tool"].as_str().unwrap_or("Unnamed tool")
        ),
        state,
        Some(pivor_core::ExecutionStepKind::McpTool),
        None,
    )
}

fn display_command(command: &str) -> std::borrow::Cow<'_, str> {
    let Some((shell, arguments)) = command.split_once(char::is_whitespace) else {
        return command.into();
    };
    let shell = shell.rsplit('/').next().unwrap_or(shell);
    let Some((flag, script)) = arguments.trim_start().split_once(char::is_whitespace) else {
        return command.into();
    };
    if !matches!(shell, "sh" | "bash" | "zsh" | "dash" | "ksh")
        || !matches!(flag, "-c" | "-lc" | "-cl")
    {
        return command.into();
    }
    let script = script.trim();
    if let Some(inner) = script
        .strip_prefix('\'')
        .and_then(|text| text.strip_suffix('\''))
        && inner.split("'\\''").all(|part| !part.contains('\''))
    {
        return if inner.contains("'\\''") {
            inner.replace("'\\''", "'").into()
        } else {
            inner.into()
        };
    }
    script
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'))
        .filter(|inner| inner.split("\\\"").all(|part| !part.contains('"')))
        .unwrap_or(script)
        .into()
}

fn file_change_summary(changes: &Value) -> (String, Option<String>) {
    let mut seen = std::collections::HashSet::new();
    let paths: Vec<_> = changes
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|change| super::first_nonblank([&change["path"]]))
        .filter(|path| seen.insert(*path))
        .collect();
    match paths.as_slice() {
        [] => ("Editing files".into(), None),
        [path] => ("Edit file".into(), Some((*path).into())),
        paths => {
            let count = paths.len();
            let shown = &paths[..count.min(4)];
            let suffix = if count > shown.len() {
                format!(" +{}", count - shown.len())
            } else {
                String::new()
            };
            let mut detail = shown.join(", ");
            if detail.len() + suffix.len() > super::MAX_STEP_DETAIL_BYTES {
                let path_limit =
                    (super::MAX_STEP_DETAIL_BYTES - suffix.len() - 2 * (shown.len() - 1))
                        / shown.len();
                detail = shown
                    .iter()
                    .map(|path| super::normalize_step_text(path, path_limit))
                    .collect::<Vec<_>>()
                    .join(", ");
            }
            detail.push_str(&suffix);
            (format!("Edit {count} files"), Some(detail))
        }
    }
}

pub(super) const DIRECTORIES: super::DirectoryRule =
    super::DirectoryRule::Profile("CODEX_HOME", ".codex");

pub fn mcp_config_path(home: &Path) -> PathBuf {
    home.join("config.toml")
}

pub fn plugin_files(home: &Path) -> Vec<super::PluginFile> {
    vec![super::PluginFile::delegation_skill(
        home.join("skills/pivor/SKILL.md"),
        SKILL_TEMPLATE,
        SKILL_VERSION,
        false,
    )]
}

pub fn configured_mcp_command(bytes: &[u8]) -> Option<String> {
    let doc = std::str::from_utf8(bytes)
        .ok()?
        .parse::<DocumentMut>()
        .ok()?;
    doc.get("mcp_servers")?
        .get("pivor")?
        .get("command")?
        .as_str()
        .map(str::to_owned)
}

pub fn merge_mcp_config(
    bytes: &[u8],
    server: &Value,
    replace: bool,
) -> Result<(Vec<u8>, bool), ApiError> {
    let text = std::str::from_utf8(bytes).map_err(|_| invalid_mcp_config())?;
    let mut doc = text
        .parse::<DocumentMut>()
        .map_err(|_| invalid_mcp_config())?;
    if doc.get("mcp_servers").is_none() {
        doc["mcp_servers"] = Item::Table(Table::new());
    }
    let servers = doc["mcp_servers"]
        .as_table_like_mut()
        .ok_or_else(invalid_mcp_config)?;
    if let Some(current) = servers.get("pivor") {
        let same = current.as_table_like().is_some_and(|table| {
            table.len() == 2
                && table.get("command").and_then(Item::as_str) == server["command"].as_str()
                && table
                    .get("args")
                    .and_then(Item::as_array)
                    .is_some_and(|args| {
                        args.iter().map(|v| v.as_str()).eq(server["args"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(Value::as_str))
                    })
        });
        if same {
            return Ok((bytes.to_vec(), false));
        }
        if !replace {
            return Err(mcp_conflict());
        }
    }
    let mut table = Table::new();
    table["command"] = value(server["command"].as_str().unwrap());
    let mut args = toml_edit::Array::new();
    for arg in server["args"].as_array().unwrap() {
        args.push(arg.as_str().unwrap());
    }
    table["args"] = value(args);
    servers.insert("pivor", Item::Table(table));
    Ok((doc.to_string().into_bytes(), true))
}

#[cfg(test)]
mod tests;
