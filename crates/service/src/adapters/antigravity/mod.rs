mod approval;
use super::{
    AnswerKind, EvidencePolicy, ParsedOutput, TurnEvidence, effort_values, merge_json_mcp_config,
};
use crate::{
    executables::ExecutableEnvironment,
    process::model_query::{query_error, text_query},
};
pub(super) use approval::{Antigravity, approval_mode, interactive_command};
use pivor_core::{
    ApiError, CliConfig, CliId, CliModel, CliModelCatalog, PermissionMode, StartTaskRequest,
    TaskRecord, TaskState,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tokio::process::Command;

pub(super) async fn query_models(
    command: Command,
    help: Command,
) -> Result<CliModelCatalog, ApiError> {
    let text = text_query(command, &["models"]).await?;
    let help = text_query(help, &["--help"]).await?;
    let reasoning_efforts = help
        .lines()
        .find(|line| line.split_whitespace().next() == Some("--effort"))
        .and_then(|line| line.split_once("--effort"))
        .and_then(|(_, text)| text.split_once('('))
        .and_then(|(_, text)| text.split_once(')'))
        .map(|(range, _)| effort_values(range))
        .unwrap_or_default();
    let models = text
        .lines()
        .filter_map(|line| {
            let (id, name) = line.split_once('\t')?;
            if !crate::models::valid_override(id) {
                return None;
            }
            Some(CliModel {
                id: id.to_owned(),
                name: name.trim().to_owned(),
                reasoning_efforts: reasoning_efforts.clone(),
                default_reasoning_effort: None,
                reasoning_efforts_known: None,
            })
        })
        .collect::<Vec<_>>();
    if models.is_empty() {
        return Err(query_error(
            "Antigravity returned no recognizable model list. Check the CLI login and version",
        ));
    }
    let reasoning_override = !reasoning_efforts.is_empty();
    Ok(CliModelCatalog {
        cli_id: CliId::Antigravity,
        models,
        default_model: None,
        reasoning_override,
        reasoning_efforts,
        model_override: true,
        model_list_supported: true,
        detail: if reasoning_override {
            "Models come from agy models. The CLI help lists general effort levels, and the CLI validates them for the selected model"
        } else {
            "Models come from agy models. This CLI version lists no queryable effort levels. Use the CLI settings"
        }
        .into(),
    })
}

pub async fn check_output_schema(
    executable: &Path,
    environment: &ExecutableEnvironment,
) -> Result<(), ApiError> {
    let help = environment
        .help_output(pivor_core::CliId::Antigravity, executable, &["--help"])
        .await
        .map_err(|reason| {
            ApiError::new(
                "unsupported_capability",
                format!("Could not check whether Antigravity supports --json-schema: {reason}"),
            )
        })?;
    if !help
        .lines()
        .any(|line| line.split_whitespace().next() == Some("--json-schema"))
    {
        return Err(ApiError::new(
            "unsupported_capability",
            "This version of Antigravity does not support --json-schema",
        ));
    }
    Ok(())
}

pub(super) fn native_mode(config: &CliConfig) -> &'static str {
    match config.permission {
        PermissionMode::ReadOnly => "plan",
        PermissionMode::AllowEdits if super::auto_review_enabled(config) => "auto",
        PermissionMode::AllowEdits => "accept-edits",
    }
}

pub(super) fn sandbox_options(config: &CliConfig) -> (&[String], &[String]) {
    match config.permission {
        PermissionMode::ReadOnly => (&[], &[]),
        PermissionMode::AllowEdits if config.interactive_approval => {
            (&[], &config.antigravity_sandbox.writable_roots)
        }
        PermissionMode::AllowEdits => (
            &config.antigravity_sandbox.allowed_domains,
            &config.antigravity_sandbox.writable_roots,
        ),
    }
}

fn add_writable_roots(command: &mut Command, roots: &[String]) {
    for root in roots {
        command.args(["--add-dir", root]);
    }
}

pub fn configure_command(
    command: &mut Command,
    config: &CliConfig,
    request: &StartTaskRequest,
    session_id: Option<&str>,
    output_schema: Option<&Path>,
) -> Result<(), ApiError> {
    command
        .args(["--output-format", "stream-json", "--sandbox", "--mode"])
        .arg(native_mode(config));
    let (allowed_domains, writable_roots) = sandbox_options(config);
    add_writable_roots(command, writable_roots);
    if !allowed_domains.is_empty() {
        let allow = allowed_domains
            .iter()
            .map(|domain| format!("read_url({domain})"))
            .collect::<Vec<_>>();
        command
            .arg("--settings")
            .arg(json!({"permissions": {"allow": allow}}).to_string());
    }
    if let Some(model) = config.model.as_deref().filter(|value| !value.is_empty()) {
        command.args(["--model", model]);
    }
    if let Some(effort) = request.reasoning_effort.as_deref() {
        command.args(["--effort", effort]);
    }
    if let Some(path) = output_schema {
        command.arg("--json-schema").arg(path);
    }
    if let Some(session_id) = session_id {
        command.args(["--conversation", session_id]);
    }
    command.arg("--print").arg(&request.prompt);
    Ok(())
}

pub fn ingest_output(output: &mut ParsedOutput, kind: &str, value: &Value) {
    if matches!(kind, "init" | "result") {
        let values = [&value["result"], value];
        output.set_resolved_model(super::first_nonblank(values.map(|value| &value["model"])));
        output.set_resolved_reasoning_effort(super::first_nonblank(values.into_iter().flat_map(
            |value| {
                [
                    &value["effort"],
                    &value["thought_level"],
                    &value["reasoning_effort"],
                ]
            },
        )));
    }
    if kind == "init" {
        output.set_session_id(value["conversation_id"].as_str());
    }
    if kind == "step_update"
        && value["step_update"]["step_type"] == "agent_response"
        && let Some(delta) = value["step_update"]["text_delta"].as_str()
    {
        output.append_delta(delta);
    }
    if kind == "result" {
        let result = &value["result"];
        let response = result["response"]
            .as_str()
            .filter(|text| !text.trim().is_empty());
        output.completed = true;
        output.set_session_id(result["conversation_id"].as_str());
        if result["status"] != "SUCCESS" {
            output.report_failure(
                &result["error"],
                "Antigravity did not report success. Check the events",
            );
        } else if output.output_schema
            && let Some(structured) = result.get("structured_output")
        {
            output.replace_final_answer(&structured.to_string());
            return;
        } else if (output.output_schema || response.is_none())
            && result["denied_actions"]
                .as_array()
                .is_some_and(|actions| !actions.is_empty())
        {
            output.report_failure(
                &Value::Null,
                "Permission denied by Antigravity in non-interactive mode. Enable interactive approval for Antigravity to review the operation and retry",
            );
            return;
        } else if output.output_schema {
            output.report_failure(
                &Value::Null,
                "Antigravity did not return structured output for the requested schema",
            );
            return;
        }
        if let Some(text) = response {
            output.replace_final_answer(text);
        }
    }
}

pub(super) fn handoff_evidence(task: &TaskRecord, policy: &EvidencePolicy) -> TurnEvidence {
    let confirmed = task.state == TaskState::Succeeded;
    let structured = if confirmed && task.answer_span.is_none() && !task.interactive_approval {
        task.events
            .iter()
            .rev()
            .find(|event| event.kind == "result")
            .and_then(|event| serde_json::from_str::<Value>(&event.text).ok())
            .filter(|value| value["result"]["status"] == "SUCCESS")
            .and_then(|value| {
                value["result"]
                    .get("structured_output")
                    .map(Value::to_string)
            })
    } else {
        None
    };
    let answer = structured
        .and_then(|text| super::answer_evidence(&text, AnswerKind::Structured, false, policy))
        .or_else(|| super::output_answer(task, policy, confirmed && !task.interactive_approval));
    let steps = super::evidence_steps(task, |event| {
        task.interactive_approval && event.kind == "interactive"
    });
    super::turn_evidence(
        task,
        policy,
        answer,
        super::action_evidence(steps, true),
        super::task_diagnostic(task).into_iter().collect(),
        task.interactive_approval,
    )
}

#[cfg(test)]
#[test]
fn captures_settings_from_stream_json_init_and_result() {
    let mut output = ParsedOutput::default();
    output.ingest(
        CliId::Antigravity,
        r#"{"event":"init","model":"default","thought_level":"low"}"#,
    );
    assert_eq!(output.resolved_model.as_deref(), Some("default"));
    assert_eq!(output.resolved_reasoning_effort.as_deref(), Some("low"));
    output.ingest(CliId::Antigravity, r#"{"event":"result","result":{"status":"SUCCESS","model":"actual","reasoning_effort":"high"}}"#);
    assert_eq!(output.resolved_model.as_deref(), Some("actual"));
    assert_eq!(output.resolved_reasoning_effort.as_deref(), Some("high"));
}

#[cfg(test)]
#[test]
fn reports_denied_actions_when_a_success_result_has_no_response() {
    let mut output = ParsedOutput::default();
    output.ingest(
        CliId::Antigravity,
        r#"{"event":"result","result":{"status":"SUCCESS","conversation_id":"native","response":"","denied_actions":[{"action":"command","display_name":"Bash"}]}}"#,
    );
    let failure = output.failure_detail.unwrap();
    assert_eq!(
        failure.category,
        pivor_core::TaskFailureCategory::PermissionDenied
    );
    assert!(failure.message.contains("interactive approval"));
    assert!(output.completed);
    assert_eq!(output.session_id.as_deref(), Some("native"));
    assert!(output.answer.is_empty());
    assert!(output.answer_span.is_none());
}

#[cfg(test)]
#[test]
fn blank_success_result_preserves_streamed_text() {
    let mut output = ParsedOutput::default();
    output.ingest(
        CliId::Antigravity,
        r#"{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"Completed the edit."}}"#,
    );
    output.ingest(
        CliId::Antigravity,
        r#"{"event":"result","result":{"status":"SUCCESS","response":" ","denied_actions":[]}}"#,
    );
    assert_eq!(output.answer, "Completed the edit.");
    assert!(output.failure.is_none());
}

#[cfg(test)]
#[test]
fn summarizes_only_reported_response_steps() {
    let mut output = ParsedOutput::default();
    output.ingest(
        CliId::Antigravity,
        r#"{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"  Checking\n files  "}}"#,
    );
    assert_eq!(
        output.steps[0].kind,
        Some(pivor_core::ExecutionStepKind::Message)
    );
    assert_eq!(output.steps[0].detail.as_deref(), Some("Checking files"));
    output.ingest(
        CliId::Antigravity,
        r#"{"event":"step_update","step_update":{"step_type":"unknown"}}"#,
    );
    assert!(output.steps.is_empty());
}

pub fn plugin_dir(home: &Path) -> PathBuf {
    home.join(".gemini/config/plugins/pivor")
}

pub fn mcp_config_path(home: &Path) -> PathBuf {
    plugin_dir(home).join("mcp_config.json")
}

pub fn extra_detection_paths(home: &Path) -> Vec<PathBuf> {
    let mut paths = vec![plugin_dir(home)];
    paths.extend(legacy_cleanup_paths(home));
    paths
}

pub fn legacy_cleanup_paths(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join(".gemini/antigravity/mcp_config.json"),
        home.join(".gemini/config/mcp_config.json"),
    ]
}

pub fn plugin_files(home: &Path) -> Vec<super::PluginFile> {
    let dir = plugin_dir(home);
    vec![
        super::PluginFile {
            id: "plugin_manifest",
            label: "Plugin manifest",
            path: dir.join("plugin.json"),
            contents: plugin_manifest_bytes(),
            backup_on_replace: false,
        },
        super::PluginFile::delegation_skill(
            dir.join("skills/pivor/SKILL.md"),
            SKILL_TEMPLATE,
            PLUGIN_VERSION,
            false,
        ),
    ]
}

pub fn obsolete_plugin_files(home: &Path) -> Vec<PathBuf> {
    vec![plugin_dir(home).join("agents/pivor.md")]
}

pub fn has_legacy_global_pivor(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    serde_json::from_slice::<Value>(bytes)
        .ok()
        .and_then(|doc| doc.get("mcpServers").and_then(Value::as_object).cloned())
        .is_some_and(|servers| servers.contains_key("pivor"))
}

pub fn remove_legacy_global_pivor(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.is_empty() {
        return None;
    }
    let mut doc: Value = serde_json::from_slice(bytes).ok()?;
    let servers = doc.get_mut("mcpServers")?.as_object_mut()?;
    servers.remove("pivor")?;
    let mut updated = serde_json::to_vec_pretty(&doc).ok()?;
    updated.push(b'\n');
    Some(updated)
}

const PLUGIN_VERSION: &str = env!("CARGO_PKG_VERSION");

fn plugin_manifest_bytes() -> Vec<u8> {
    let manifest = serde_json::json!({
        "name": "pivor",
        "displayName": "Pivor",
        "description": "Antigravity skill and MCP integration for Pivor. Delegates tasks directly to local Agent CLIs (Codex, ZCode, DeepSeek, Antigravity, Hermes) with isolated context, multi-turn task_resume follow-ups, independent task_handoff reviews, cancellation, permission downgrade, and zero-polling wait_command support.",
        "version": PLUGIN_VERSION,
        "suggestedPrompts": [
            "Use Pivor to have Codex review the changes in this workspace",
            "List available local CLIs and Codex models",
            "Use Pivor to have Codex investigate this issue, then follow up in the same session"
        ]
    });
    let mut bytes = serde_json::to_vec_pretty(&manifest).unwrap();
    bytes.push(b'\n');
    bytes
}

const SKILL_TEMPLATE: &str = include_str!("SKILL.md");

pub fn execution_steps(kind: &str, value: &Value) -> Vec<pivor_core::ExecutionStep> {
    use pivor_core::{ExecutionStepKind, ExecutionStepState};
    if kind == "step_update" && value["step_update"]["step_type"] == "agent_response" {
        return vec![super::execution_step(
            Some("agent_response"),
            "Generating response",
            ExecutionStepState::Running,
            Some(ExecutionStepKind::Message),
            value["step_update"]["text_delta"].as_str(),
        )];
    }
    if kind == "result" {
        return vec![super::execution_step(
            Some("agent_response"),
            "Generating response",
            if value["result"]["status"] == "SUCCESS" {
                ExecutionStepState::Completed
            } else {
                ExecutionStepState::Failed
            },
            Some(ExecutionStepKind::Message),
            value["result"]["response"].as_str(),
        )];
    }
    Vec::new()
}

pub fn configured_mcp_command(bytes: &[u8]) -> Option<String> {
    let doc: Value = serde_json::from_slice(bytes).ok()?;
    doc["mcpServers"]["mcp"]["command"]
        .as_str()
        .map(str::to_owned)
}

pub fn merge_mcp_config(
    bytes: &[u8],
    server: &Value,
    replace: bool,
) -> Result<(Vec<u8>, bool), ApiError> {
    merge_json_mcp_config(
        bytes,
        server,
        replace,
        &["mcpServers"],
        "mcp",
        Some("pivor"),
    )
}
