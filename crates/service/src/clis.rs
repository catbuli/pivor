use crate::{
    adapters,
    executables::{ExecutableEnvironment, StartupCheck},
};
use pivor_core::*;
use serde_json::Value;
use std::{path::Path, sync::Arc};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

pub async fn inspect_cli_availability(
    config: CliConfig,
    environment: &Arc<ExecutableEnvironment>,
    stopping: CancellationToken,
) -> CliStatus {
    let path = environment.resolve(config.id, &config.executable);
    let check = match path.as_deref() {
        Some(path) if config.enabled => {
            Some(environment.startup_status(config.id, path, stopping).await)
        }
        _ => None,
    };
    let available = matches!(check, Some(Ok(_)));
    let startup_checking = matches!(check, Some(Ok(StartupCheck::Checking)));
    let startup_verified = matches!(check, Some(Ok(StartupCheck::Verified(_))));
    let startup_timeout_secs = check
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .and_then(StartupCheck::timeout_secs);
    let interactive_approval = adapters::supports_approval(config.id);
    let cancellation = adapters::supports_cancellation(config.id);
    let model_override = adapters::supports_model_override(config.id);
    let reasoning_override = adapters::supports_reasoning_override(config.id);
    let output_schema = adapters::supports_output_schema(&config);
    let bundled_app = path
        .as_deref()
        .and_then(|path| adapters::bundled_app(config.id, path))
        .map(str::to_owned);
    let account_auth = adapters::account_auth(config.id, path.as_deref());
    CliStatus {
        detail: match check {
            Some(Ok(result)) => result.detail(),
            Some(Err(reason)) => format!("CLI startup check failed: {reason}"),
            None if !config.enabled => "Disabled. CLI startup check skipped".into(),
            None => format!(
                "Executable not found: {}. Check the path or install the CLI",
                config.executable
            ),
        },
        config,
        available,
        startup_checking,
        startup_verified,
        startup_timeout_secs,
        resolved_path: path.map(|path| path.to_string_lossy().into_owned()),
        bundled_app,
        capabilities: CliCapabilities {
            account_auth,
            structured_output: true,
            output_schema,
            cancellation,
            resume: true,
            interactive_approval,
            model_override,
            reasoning_override,
            reasoning_efforts: Vec::new(),
        },
    }
}

pub(crate) fn agent_status(agent: AgentConfig, cli: &CliStatus) -> AgentStatus {
    let config = &cli.config;
    let permission = agent.permission.unwrap_or(config.permission);
    let unavailable_reason = if !config.enabled {
        Some("The CLI is disabled")
    } else if cli.resolved_path.is_none() {
        Some("The CLI executable was not found")
    } else if !cli.available {
        Some("The CLI startup check failed")
    } else if permission == PermissionMode::AllowEdits
        && config.permission == PermissionMode::ReadOnly
    {
        Some("The agent permission exceeds the CLI permission limit")
    } else if permission == PermissionMode::ReadOnly {
        adapters::read_only_restriction(config.id)
    } else {
        None
    };
    AgentStatus {
        agent_id: agent.id,
        name: agent.name,
        description: agent.description,
        cli_id: config.id,
        available: unavailable_reason.is_none(),
        unavailable_reason: unavailable_reason.map(str::to_owned),
        model: agent.model.or_else(|| config.model.clone()),
        reasoning_effort: agent
            .reasoning_effort
            .or_else(|| config.reasoning_effort.clone()),
        permission,
        permission_limit: config.permission,
        worktree: agent.worktree,
        has_instructions: agent
            .instructions
            .is_some_and(|text| !text.trim().is_empty()),
    }
}

pub(crate) struct PreparedCommand {
    pub command: Command,
    pub temporary_file: Option<tempfile::TempPath>,
    pub resolved_settings: ResolvedSettings,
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

pub(crate) async fn prepare_cli_command(
    config: &CliConfig,
    request: &StartTaskRequest,
    execution_cwd: &Path,
    session_id: Option<&str>,
    environment: &ExecutableEnvironment,
    data_dir: &Path,
) -> Result<PreparedCommand, ApiError> {
    let path = environment
        .resolve(config.id, &config.executable)
        .ok_or_else(|| ApiError::new("cli_unavailable", "CLI not found. Check the path"))?;
    let execution_request = StartTaskRequest {
        cwd: execution_cwd.to_string_lossy().into_owned(),
        ..request.clone()
    };
    adapters::prepare_command(
        config,
        &execution_request,
        session_id,
        &path,
        execution_cwd,
        environment,
        data_dir,
    )
    .await
}

#[derive(Default)]
pub struct ParsedOutput {
    pub steps: Vec<ExecutionStep>,
    pub session_id: Option<String>,
    pub resolved_model: Option<String>,
    pub resolved_reasoning_effort: Option<String>,
    pub answer: String,
    pub final_answer: Option<std::ops::Range<usize>>,
    pub answer_span: Option<AnswerSpan>,
    pub completed: bool,
    pub cancelled: bool,
    pub failure: Option<String>,
    pub failure_detail: Option<TaskFailure>,
    pub truncated: bool,
    pub execution_unconfirmed: bool,
    pub output_schema: bool,
}

impl ParsedOutput {
    pub fn set_resolved_model(&mut self, model: Option<&str>) -> bool {
        update_resolved_value(&mut self.resolved_model, model)
    }

    pub fn set_resolved_reasoning_effort(&mut self, effort: Option<&str>) -> bool {
        update_resolved_value(&mut self.resolved_reasoning_effort, effort)
    }

    pub fn report_failure(&mut self, error: &Value, fallback: &str) {
        let failure = crate::task_failure::from_error(error, fallback);
        self.failure = Some(failure.message.clone());
        self.failure_detail = Some(failure);
    }

    pub fn ingest(&mut self, id: CliId, line: &str) -> String {
        self.steps.clear();
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return "output".into();
        };
        let kind = value["type"]
            .as_str()
            .or_else(|| value["event"].as_str())
            .unwrap_or("event");
        adapters::ingest_output(self, id, kind, &value);
        self.steps = adapters::execution_steps(id, kind, &value);
        self.steps.truncate(16);
        for step in &mut self.steps {
            for text in std::iter::once(&mut step.title).chain(step.id.iter_mut()) {
                if text.len() > 512 {
                    let mut end = 512;
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    text.truncate(end);
                }
            }
        }
        kind.into()
    }

    pub fn append_answer(&mut self, text: &str) {
        if !self.answer.is_empty() {
            self.append_delta("\n");
        }
        self.append_delta(text);
    }

    pub fn append_final_answer(&mut self, text: &str) {
        let range = self.append_answer_range(text);
        self.mark_answer(range.start);
        self.final_answer = Some(range);
    }

    pub fn append_schema_candidate(&mut self, text: &str) {
        self.final_answer = Some(self.append_answer_range(text));
    }

    fn append_answer_range(&mut self, text: &str) -> std::ops::Range<usize> {
        let start = self.answer.len() + usize::from(!self.answer.is_empty());
        self.append_answer(text);
        start.min(self.answer.len())..self.answer.len()
    }

    pub fn set_session_id(&mut self, session: Option<&str>) {
        if let Some(session) = session.filter(|session| !session.trim().is_empty()) {
            self.session_id = Some(session.into());
        }
    }

    pub fn append_delta(&mut self, text: &str) {
        if !self.truncated {
            let end = text.floor_char_boundary(MAX_LOG_BYTES - self.answer.len());
            self.answer.push_str(&text[..end]);
            self.truncated = end < text.len();
        }
    }

    pub fn replace_answer(&mut self, text: &str) {
        self.answer.clear();
        self.answer_span = None;
        self.final_answer = None;
        self.truncated = false;
        self.append_delta(text);
    }

    pub fn replace_final_answer(&mut self, text: &str) {
        self.replace_answer(text);
        self.final_answer = Some(0..self.answer.len());
        self.mark_answer(0);
    }

    fn mark_answer(&mut self, start: usize) {
        let end = self.answer.len();
        self.answer_span = Some(AnswerSpan {
            start: start as u32,
            end: end as u32,
        });
    }
}

fn update_resolved_value(target: &mut Option<String>, value: Option<&str>) -> bool {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return false;
    };
    if target.as_deref() == Some(value) {
        return false;
    }
    *target = Some(value.into());
    true
}

#[cfg(test)]
mod tests;
