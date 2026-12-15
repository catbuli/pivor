use super::TaskManager;
use crate::{clis, executables::ExecutableEnvironment, service_log};
use pivor_core::*;
use std::{path::Path, sync::Arc};

impl TaskManager {
    pub async fn settings(&self) -> Result<Settings, ApiError> {
        self.0.store.settings().await
    }

    pub async fn save_settings(&self, mut settings: Settings) -> Result<Settings, ApiError> {
        let _guard = self.0.starts.lock().await;
        validate_settings(&mut settings).inspect_err(|error| {
            crate::log_operation_failure(
                "service/settings",
                "Service settings validation failed",
                error,
            );
        })?;
        let settings = self.0.store.save_settings(settings).await?;
        {
            let mut scheduler = self.0.scheduler.lock().await;
            scheduler.limit = settings.max_concurrent_tasks;
            scheduler.allow_concurrent_directory_writes =
                settings.allow_concurrent_directory_writes;
        }
        self.0.schedule_changed.notify_waiters();
        service_log::record(
            ServiceLogLevel::Info,
            "service/settings",
            "Service settings saved",
            None,
        );
        Ok(settings)
    }

    pub async fn agents(&self) -> Result<Vec<CliStatus>, ApiError> {
        let environment = self.executable_environment(false).await;
        let mut checks = tokio::task::JoinSet::new();
        for (index, config) in self.settings().await?.agents.into_iter().enumerate() {
            let environment = environment.clone();
            let stopping = self.0.stopping.clone();
            checks.spawn(async move {
                (
                    index,
                    clis::inspect_cli_availability(config, &environment, stopping).await,
                )
            });
        }
        let mut statuses = Vec::new();
        while let Some(result) = checks.join_next().await {
            statuses.push(result.map_err(crate::internal)?);
        }
        statuses.sort_by_key(|(index, _)| *index);
        let mut statuses: Vec<_> = statuses.into_iter().map(|(_, status)| status).collect();
        for status in &mut statuses {
            status.capabilities.reasoning_efforts = self
                .0
                .models
                .cached_efforts(status.config.id, &status.config.executable, &environment)
                .await;
        }
        Ok(statuses)
    }

    pub async fn executable_environment(&self, refresh: bool) -> Arc<ExecutableEnvironment> {
        self.0.executables.environment(refresh).await
    }

    pub async fn discover_executables(
        &self,
        request: DiscoverExecutablesRequest,
    ) -> Result<ExecutableCandidates, ApiError> {
        validate_executable_request(&request.executable)?;
        let environment = self
            .executable_environment(request.mode != ExecutableDiscoveryMode::Check)
            .await;
        tokio::select! {
            biased;
            _ = self.0.stopping.cancelled() => Err(Self::stopping_error()),
            result = environment.discover(request.cli_id, &request.executable, request.mode) => result,
        }
    }

    pub async fn discover_agent_models(
        &self,
        request: DiscoverCliModelsRequest,
    ) -> Result<CliModelCatalog, ApiError> {
        validate_executable_request(&request.executable)?;
        let environment = self.executable_environment(request.refresh).await;
        self.0
            .models
            .query(
                request.cli_id,
                &request.executable,
                &environment,
                request.refresh,
            )
            .await
    }

    pub async fn agent_models(
        &self,
        request: CliModelsRequest,
    ) -> Result<CliModelCatalog, ApiError> {
        let agent = self
            .settings()
            .await?
            .agents
            .into_iter()
            .find(|agent| agent.id == request.cli_id)
            .ok_or_else(|| ApiError::new("agent_unavailable", "This Agent is not configured"))?;
        self.discover_agent_models(DiscoverCliModelsRequest {
            cli_id: request.cli_id,
            executable: agent.executable,
            refresh: request.refresh,
        })
        .await
    }
}

fn valid_executable(executable: &str) -> bool {
    !executable.trim().is_empty() && executable.len() <= 4096
}

fn validate_executable_request(executable: &str) -> Result<(), ApiError> {
    if valid_executable(executable) {
        Ok(())
    } else {
        Err(ApiError::new(
            "invalid_request",
            "The CLI path must be between 1 and 4096 bytes",
        ))
    }
}

fn trim_override(value: Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn validate_settings(settings: &mut Settings) -> Result<(), ApiError> {
    let warning = settings.task_inactivity_warning_secs;
    let timeout = settings.task_inactivity_timeout_secs;
    if [warning, timeout]
        .into_iter()
        .flatten()
        .any(|value| !super::TASK_INACTIVITY_SECS.contains(&value))
    {
        return Err(ApiError::new(
            "invalid_settings",
            "Task inactivity warning and timeout must each be 1 to 86400 seconds or disabled",
        ));
    }
    if let (Some(warning), Some(timeout)) = (warning, timeout)
        && warning >= timeout
    {
        return Err(ApiError::new(
            "invalid_settings",
            "The inactivity warning must be earlier than the inactivity timeout",
        ));
    }
    if !(1..=MAX_CONCURRENT_TASKS).contains(&settings.max_concurrent_tasks)
        || settings
            .history_retention_days
            .is_some_and(|days| !(1..=3650).contains(&days))
    {
        return Err(ApiError::new(
            "invalid_settings",
            "Concurrent tasks must be set to 1 to 8 and history retention to 1 to 3650 days",
        ));
    }
    if settings.agents.len() != CliId::ALL.len()
        || CliId::ALL.iter().any(|id| {
            settings
                .agents
                .iter()
                .filter(|agent| agent.id == *id)
                .count()
                != 1
        })
    {
        return Err(ApiError::new(
            "invalid_settings",
            "Configure Codex, Antigravity, ZCode, DeepSeek Harness, Hermes, and Claude Code exactly once each",
        ));
    }
    for agent in &mut settings.agents {
        if agent.interactive_approval && !crate::adapters::supports_approval(agent.id) {
            return Err(ApiError::new(
                "unsupported_capability",
                "This CLI does not support interactive approval",
            ));
        }
        agent.model = trim_override(agent.model.take());
        agent.reasoning_effort = trim_override(agent.reasoning_effort.take());
        if agent.id != CliId::Codex && agent.codex_sandbox != CodexSandboxConfig::default() {
            return Err(ApiError::new(
                "unsupported_permission",
                "Sandbox network access and additional writable directories are only supported for Codex",
            ));
        }
        let writable_roots_active = agent.enabled && agent.permission == PermissionMode::AllowEdits;
        let roots = &mut agent.codex_sandbox.writable_roots;
        if roots.len() > 32 {
            return Err(ApiError::new(
                "invalid_settings",
                "Configure at most 32 additional writable directories",
            ));
        }
        for root in roots.iter_mut() {
            let trimmed = root.trim();
            if trimmed.len() > 4096
                || trimmed.chars().any(char::is_control)
                || !Path::new(trimmed).is_absolute()
            {
                return Err(ApiError::new(
                    "invalid_settings",
                    "Additional writable directories must be absolute paths without control characters",
                ));
            }
            if !writable_roots_active {
                *root = trimmed.to_owned();
                continue;
            }
            let path = std::fs::canonicalize(trimmed).map_err(|_| {
                ApiError::new(
                    "invalid_settings",
                    "Additional writable directories must already exist",
                )
            })?;
            if !path.is_dir() {
                return Err(ApiError::new(
                    "invalid_settings",
                    "Additional writable paths must be directories",
                ));
            }
            *root = path.to_string_lossy().into_owned();
        }
        roots.sort();
        roots.dedup();
    }
    if settings.agents.iter().any(|agent| {
        !valid_executable(&agent.executable)
            || agent
                .model
                .as_deref()
                .is_some_and(|model| !crate::models::valid_override(model))
            || agent
                .reasoning_effort
                .as_deref()
                .is_some_and(|effort| !crate::models::valid_override(effort))
    }) {
        return Err(ApiError::new(
            "invalid_settings",
            "The CLI path is required. Model and reasoning effort must be 1 to 256 bytes and contain no control characters",
        ));
    }
    if let Some(restriction) = settings
        .agents
        .iter()
        .filter(|agent| agent.enabled && agent.permission == PermissionMode::ReadOnly)
        .find_map(|agent| crate::adapters::read_only_restriction(agent.id))
    {
        return Err(ApiError::new(
            "unsupported_permission",
            format!(
                "{restriction}. Disable the Agent or allow edits. Tasks use the Agent's native permissions"
            ),
        ));
    }
    if settings.restrict_workspaces {
        for workspace in &mut settings.workspaces {
            if !Path::new(workspace).is_absolute() {
                return Err(ApiError::new(
                    "invalid_workspace",
                    "The working directory must be an absolute path",
                ));
            }
            let path = std::fs::canonicalize(&workspace).map_err(|_| {
                ApiError::new(
                    "invalid_workspace",
                    "Allowed working directories must already exist",
                )
            })?;
            if !path.is_dir() {
                return Err(ApiError::new(
                    "invalid_workspace",
                    "The working path must be a directory",
                ));
            }
            *workspace = path.to_string_lossy().into_owned();
        }
    }
    settings.workspaces.sort();
    settings.workspaces.dedup();
    if let Some(agent) = settings
        .agents
        .iter()
        .find(|agent| !crate::adapters::supports_model_override(agent.id) && agent.model.is_some())
    {
        return Err(ApiError::new(
            "unsupported_model_override",
            format!(
                "{} CLI does not support --model. Select the model in that CLI first",
                agent.id.executable()
            ),
        ));
    }
    if settings.agents.iter().any(|agent| {
        agent.reasoning_effort.is_some() && !crate::adapters::supports_reasoning_override(agent.id)
    }) {
        return Err(ApiError::new(
            "unsupported_capability",
            "This CLI entry point does not support reasoning effort overrides",
        ));
    }
    for agent in &settings.agents {
        crate::adapters::validate_model_settings(
            agent.id,
            agent.model.as_deref(),
            agent.reasoning_effort.as_deref(),
        )?;
    }
    Ok(())
}
