use crate::{
    adapters::{self, CommandResume, PreparedCommand},
    executables::{ExecutableEnvironment, StartupCheck},
};
use pivor_core::*;
use std::{path::Path, sync::Arc};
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
    let auto_review = config.id.supports_auto_review();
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
            auto_review,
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

pub(crate) async fn prepare_cli_command(
    config: &CliConfig,
    request: &StartTaskRequest,
    execution_cwd: &Path,
    resume: Option<CommandResume<'_>>,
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
        resume,
        &path,
        execution_cwd,
        environment,
        data_dir,
    )
    .await
}

#[cfg(test)]
mod tests;
