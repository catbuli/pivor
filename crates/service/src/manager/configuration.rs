use super::TaskManager;
use crate::{adapters, clis, executables::ExecutableEnvironment, models, service_log};
use pivor_core::*;
use std::{collections::HashSet, path::Path, sync::Arc};

impl TaskManager {
    pub async fn settings(&self) -> Result<Settings, ApiError> {
        self.0.store.settings().await
    }

    pub async fn save_settings(&self, mut settings: Settings) -> Result<Settings, ApiError> {
        let previous = self.settings().await?;
        validate_settings(&mut settings, &previous.agents).inspect_err(|error| {
            crate::log_operation_failure(
                "service/settings",
                "Service settings validation failed",
                error,
            );
        })?;
        self.validate_context_summary_config(&mut settings).await?;
        let _guard = self.0.starts.lock().await;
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

    async fn validate_context_summary_config(
        &self,
        settings: &mut Settings,
    ) -> Result<(), ApiError> {
        let summary = &mut settings.context_summary;
        if !summary.enabled {
            return Ok(());
        }
        let cli = settings
            .clis
            .iter()
            .find(|cli| Some(cli.id) == summary.cli_id)
            .ok_or_else(|| {
                ApiError::new("invalid_settings", "Select a CLI for context summaries")
            })?;
        if !adapters::summary_capabilities(cli).supported {
            return Err(ApiError::new(
                "unsupported_capability",
                "Context summaries require read-only execution and confirmed cancellation",
            ));
        }
        validate_overrides(cli.id, &mut summary.model, &mut summary.reasoning_effort)?;
        let model = summary.model.as_deref().or(cli.model.as_deref());
        let effort = summary
            .reasoning_effort
            .as_deref()
            .or(cli.reasoning_effort.as_deref());
        adapters::validate_model_settings(cli.id, model, effort)?;
        if cli.id == CliId::Deepseek && (model.is_some() || effort.is_some()) {
            let environment = self.executable_environment(false).await;
            self.0
                .models
                .resolve_deepseek_model(&cli.executable, &environment, model, effort)
                .await?;
        } else if let Some(effort) = effort {
            let environment = self.executable_environment(false).await;
            let catalog = self
                .0
                .models
                .query(cli.id, &cli.executable, &environment, false, None)
                .await?;
            let allowed = model
                .or(catalog.default_model.as_deref())
                .and_then(|id| catalog.models.iter().find(|model| model.id == id))
                .map(|model| &model.reasoning_efforts)
                .unwrap_or(&catalog.reasoning_efforts);
            if !allowed.iter().any(|value| value == effort) {
                return Err(ApiError::new(
                    "unsupported_reasoning_effort",
                    "The CLI or selected model does not advertise this reasoning effort",
                ));
            }
        }
        Ok(())
    }

    pub async fn clis(&self) -> Result<Vec<CliStatus>, ApiError> {
        self.cli_statuses(self.settings().await?.clis).await
    }

    pub async fn agents(&self) -> Result<Vec<AgentStatus>, ApiError> {
        let mut settings = self.settings().await?;
        settings.agents.retain(|agent| agent.enabled);
        if settings.agents.is_empty() {
            return Ok(Vec::new());
        }
        settings
            .clis
            .retain(|cli| settings.agents.iter().any(|agent| agent.cli_id == cli.id));
        let statuses = self.cli_statuses(settings.clis).await?;
        settings
            .agents
            .into_iter()
            .map(|agent| {
                let cli = statuses
                    .iter()
                    .find(|cli| cli.config.id == agent.cli_id)
                    .ok_or_else(|| {
                        ApiError::new("invalid_settings", "The agent CLI is not configured")
                    })?;
                Ok(clis::agent_status(agent, cli))
            })
            .collect()
    }

    async fn cli_statuses(&self, configs: Vec<CliConfig>) -> Result<Vec<CliStatus>, ApiError> {
        let environment = self.executable_environment(false).await;
        let mut checks = tokio::task::JoinSet::new();
        for (index, config) in configs.into_iter().enumerate() {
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

    pub async fn discover_cli_models(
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
                request.model.as_deref(),
            )
            .await
    }

    pub async fn cli_models(&self, request: CliModelsRequest) -> Result<CliModelCatalog, ApiError> {
        let cli = self
            .settings()
            .await?
            .clis
            .into_iter()
            .find(|cli| cli.id == request.cli_id)
            .ok_or_else(|| ApiError::new("cli_unavailable", "This CLI is not configured"))?;
        self.discover_cli_models(DiscoverCliModelsRequest {
            cli_id: request.cli_id,
            executable: cli.executable,
            refresh: request.refresh,
            model: request.model,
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

pub(super) fn validate_cli_permissions(cli: &CliConfig) -> Result<(), ApiError> {
    if cli.interactive_approval && cli.auto_review {
        return Err(ApiError::new(
            "invalid_settings",
            "Interactive approval and automatic review cannot both be enabled",
        ));
    }
    if cli.interactive_approval && !adapters::supports_approval(cli.id) {
        return Err(ApiError::new(
            "unsupported_capability",
            "This CLI does not support interactive approval",
        ));
    }
    if cli.auto_review && !cli.id.supports_auto_review() {
        return Err(ApiError::new(
            "unsupported_capability",
            "Automatic review is only supported for Codex, Antigravity, and DeepSeek Harness",
        ));
    }
    if cli.id != CliId::Codex && cli.codex_sandbox != CodexSandboxConfig::default() {
        return Err(ApiError::new(
            "unsupported_permission",
            "Sandbox network access and additional writable directories are only supported for Codex",
        ));
    }
    if cli.id != CliId::Antigravity
        && cli.antigravity_sandbox != AntigravitySandboxConfig::default()
    {
        return Err(ApiError::new(
            "unsupported_permission",
            "Antigravity sandbox settings are only supported for Antigravity",
        ));
    }
    if cli.id != CliId::Deepseek && cli.deepseek_sandbox != DeepseekSandboxConfig::default() {
        return Err(ApiError::new(
            "unsupported_permission",
            "DeepSeek sandbox settings are only supported for DeepSeek Harness",
        ));
    }
    Ok(())
}

pub(super) fn restrict_to_read_only(config: &mut CliConfig) {
    config.permission = PermissionMode::ReadOnly;
    config.auto_review = false;
    config.codex_sandbox = CodexSandboxConfig::default();
    config.antigravity_sandbox = AntigravitySandboxConfig::default();
    config.deepseek_sandbox = DeepseekSandboxConfig::default();
}

fn normalize_writable_roots(roots: &mut Vec<String>, active: bool) -> Result<(), ApiError> {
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
        if !active {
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
    Ok(())
}

fn normalize_allowed_domains(domains: &mut Vec<String>) -> Result<(), ApiError> {
    for domain in domains.iter_mut() {
        domain.make_ascii_lowercase();
        let mut labels = domain.rsplit('.');
        let suffix = labels.next().unwrap_or_default();
        let valid_label = |label: &str| {
            let bytes = label.as_bytes();
            bytes.len() <= 63
                && bytes.first().is_some_and(u8::is_ascii_alphanumeric)
                && bytes.last().is_some_and(u8::is_ascii_alphanumeric)
                && bytes
                    .iter()
                    .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
        };
        if domain.len() > 253
            || !valid_label(suffix)
            || suffix.bytes().all(|byte| byte.is_ascii_digit())
            || suffix
                .strip_prefix("0x")
                .is_some_and(|hex| hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
            || !labels.all(valid_label)
        {
            return Err(ApiError::new(
                "invalid_settings",
                "Antigravity allowed domains must be ASCII DNS hostnames",
            ));
        }
    }
    domains.sort();
    domains.dedup();
    if domains.len() > 32 {
        return Err(ApiError::new(
            "invalid_settings",
            "Configure at most 32 Antigravity allowed domains",
        ));
    }
    Ok(())
}

fn validate_settings(
    settings: &mut Settings,
    previous_agents: &[AgentConfig],
) -> Result<(), ApiError> {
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
    if !(1..=MAX_CONCURRENT_TASKS).contains(&settings.max_concurrent_tasks) {
        return Err(ApiError::new(
            "invalid_settings",
            format!("Concurrent tasks must be set to 1 to {MAX_CONCURRENT_TASKS}"),
        ));
    }
    if !(MAX_CONCURRENT_TASKS..=MAX_ACTIVE_TASKS).contains(&settings.max_active_tasks) {
        return Err(ApiError::new(
            "invalid_settings",
            format!("Active tasks must be set to {MAX_CONCURRENT_TASKS} to {MAX_ACTIVE_TASKS}"),
        ));
    }
    if settings
        .history_retention_days
        .is_some_and(|days| !(1..=3650).contains(&days))
    {
        return Err(ApiError::new(
            "invalid_settings",
            "History retention must be set to 1 to 3650 days or disabled",
        ));
    }
    if settings.clis.len() != CliId::ALL.len()
        || CliId::ALL
            .iter()
            .any(|id| settings.clis.iter().filter(|cli| cli.id == *id).count() != 1)
    {
        return Err(ApiError::new(
            "invalid_settings",
            "Configure Codex, Antigravity, ZCode, DeepSeek Harness, Hermes, and Claude Code exactly once each",
        ));
    }
    for cli in &mut settings.clis {
        validate_cli_permissions(cli)?;
        if !valid_executable(&cli.executable) {
            return Err(ApiError::new(
                "invalid_settings",
                "The CLI path must be between 1 and 4096 bytes",
            ));
        }
        validate_overrides(cli.id, &mut cli.model, &mut cli.reasoning_effort)?;
        let writable_roots_active = cli.enabled && cli.permission == PermissionMode::AllowEdits;
        normalize_writable_roots(&mut cli.codex_sandbox.writable_roots, writable_roots_active)?;
        normalize_writable_roots(
            &mut cli.antigravity_sandbox.writable_roots,
            writable_roots_active,
        )?;
        let deepseek_roots_active = cli.enabled && adapters::deepseek::uses_writable_roots(cli);
        normalize_writable_roots(
            &mut cli.deepseek_sandbox.writable_roots,
            deepseek_roots_active,
        )?;
        normalize_allowed_domains(&mut cli.antigravity_sandbox.allowed_domains)?;
    }
    if let Some(restriction) = settings
        .clis
        .iter()
        .filter(|cli| cli.enabled && cli.permission == PermissionMode::ReadOnly)
        .find_map(|cli| adapters::read_only_restriction(cli.id))
    {
        return Err(ApiError::new(
            "unsupported_permission",
            format!(
                "{restriction}. Disable the CLI or allow edits. Tasks use the CLI's native permissions"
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
    validate_agents(&mut settings.agents, &settings.clis, previous_agents)
}

fn validate_overrides(
    cli_id: CliId,
    model: &mut Option<String>,
    reasoning_effort: &mut Option<String>,
) -> Result<(), ApiError> {
    *model = trim_override(model.take());
    *reasoning_effort = trim_override(reasoning_effort.take());
    let model = model.as_deref();
    let effort = reasoning_effort.as_deref();
    if [model, effort]
        .into_iter()
        .flatten()
        .any(|value| !models::valid_override(value))
    {
        return Err(ApiError::new(
            "invalid_settings",
            "Model and reasoning effort must be 1 to 256 bytes and contain no control characters",
        ));
    }
    if model.is_some() && !adapters::supports_model_override(cli_id) {
        return Err(ApiError::new(
            "unsupported_model_override",
            format!(
                "{} CLI does not support --model. Select the model in that CLI first",
                cli_id.executable()
            ),
        ));
    }
    if effort.is_some() && !adapters::supports_reasoning_override(cli_id) {
        return Err(ApiError::new(
            "unsupported_capability",
            "This CLI entry point does not support reasoning effort overrides",
        ));
    }
    adapters::validate_model_settings(cli_id, model, effort)
}

fn validate_agents(
    agents: &mut [AgentConfig],
    clis: &[CliConfig],
    previous: &[AgentConfig],
) -> Result<(), ApiError> {
    if agents.len() > 64 {
        return Err(ApiError::new(
            "invalid_settings",
            "Configure at most 64 agents",
        ));
    }
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    for agent in agents {
        let id = &agent.id.0;
        let valid_id = id.strip_prefix("agt_").is_some_and(|suffix| {
            (1..=32).contains(&suffix.len())
                && suffix
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        });
        if !valid_id {
            return Err(ApiError::new(
                "invalid_settings",
                "Agent IDs must start with agt_ followed by 1 to 32 ASCII letters, digits, underscores or hyphens",
            ));
        }
        if !ids.insert(id) {
            return Err(ApiError::new(
                "invalid_settings",
                "Agent IDs must be unique",
            ));
        }
        agent.name = agent.name.trim().to_owned();
        if agent.name.is_empty()
            || agent.name.chars().count() > 64
            || !names.insert(agent.name.to_lowercase())
        {
            return Err(ApiError::new(
                "invalid_settings",
                "Agent names must be unique ignoring case and contain 1 to 64 characters after trimming",
            ));
        }
        if agent
            .description
            .as_ref()
            .is_some_and(|text| text.chars().count() > 512)
        {
            return Err(ApiError::new(
                "invalid_settings",
                "Agent descriptions must not exceed 512 characters",
            ));
        }
        if agent
            .instructions
            .as_ref()
            .is_some_and(|text| text.len() > 8 * 1024)
        {
            return Err(ApiError::new(
                "invalid_settings",
                "Agent instructions must not exceed 8 KiB",
            ));
        }
        validate_overrides(agent.cli_id, &mut agent.model, &mut agent.reasoning_effort)?;
        let cli = clis
            .iter()
            .find(|cli| cli.id == agent.cli_id)
            .ok_or_else(|| ApiError::new("invalid_settings", "The agent CLI is not configured"))?;
        if agent.permission == Some(PermissionMode::ReadOnly)
            && let Some(restriction) = adapters::read_only_restriction(cli.id)
        {
            return Err(ApiError::new("unsupported_permission", restriction));
        }
        if agent.permission == Some(PermissionMode::AllowEdits)
            && cli.permission == PermissionMode::ReadOnly
            && !previous.contains(agent)
            && (agent.enabled
                || !previous.contains(&AgentConfig {
                    enabled: true,
                    ..agent.clone()
                }))
        {
            return Err(ApiError::new(
                "permission_escalation_denied",
                "Agent permissions cannot exceed the configured CLI permission",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(id: &str, name: &str) -> AgentConfig {
        AgentConfig {
            id: AgentId(id.into()),
            name: name.into(),
            cli_id: CliId::Codex,
            enabled: true,
            description: None,
            model: None,
            reasoning_effort: None,
            permission: None,
            worktree: None,
            instructions: None,
        }
    }

    #[test]
    fn agent_ids_use_a_stable_ascii_format() {
        let clis = Settings::default().clis;
        let longest = format!("agt_{}", "a".repeat(32));
        for id in ["agt_0", "agt_Az-9_", &longest] {
            validate_agents(&mut [agent(id, "Review")], &clis, &[]).unwrap();
        }
        let too_long = format!("agt_{}", "a".repeat(33));
        for id in [
            "",
            "agt_",
            "stable-2",
            "AGT_2",
            "agt_ 2",
            "agt_2\0",
            "agt_a/b",
            "agt_a.b",
            "agt_审查",
            &too_long,
        ] {
            assert_eq!(
                validate_agents(&mut [agent(id, "Review")], &clis, &[])
                    .unwrap_err()
                    .code,
                "invalid_settings",
                "{id:?}"
            );
        }
    }

    #[test]
    fn agent_ids_and_case_insensitive_trimmed_names_must_be_unique() {
        let clis = Settings::default().clis;
        for duplicate in [
            agent("agt_1", "Other"),
            agent("agt_2", "  Äudit  "),
            agent("agt_2", "äUDIT"),
            agent("agt_2", " \t "),
        ] {
            let mut agents = [agent("agt_1", "Äudit"), duplicate];
            assert_eq!(
                validate_agents(&mut agents, &clis, &[]).unwrap_err().code,
                "invalid_settings"
            );
        }
        let mut agents: Vec<_> = (0..64)
            .map(|n| agent(&format!("agt_{n}"), &format!("Agent {n}")))
            .collect();
        validate_agents(&mut agents, &clis, &[]).unwrap();
        agents.push(agent("agt_65", "Other"));
        assert_eq!(
            validate_agents(&mut agents, &clis, &[]).unwrap_err().code,
            "invalid_settings"
        );
    }

    #[test]
    fn agent_text_limits_count_characters_and_instruction_bytes() {
        let clis = Settings::default().clis;
        let name = "审".repeat(64);
        let mut preset = agent("agt_1", &format!(" {name} "));
        preset.description = Some("查".repeat(512));
        preset.instructions = Some("🌍".repeat(2048));
        validate_agents(std::slice::from_mut(&mut preset), &clis, &[]).unwrap();
        assert_eq!(preset.name, name);
        for mut invalid in [
            AgentConfig {
                name: "审".repeat(65),
                ..preset.clone()
            },
            AgentConfig {
                description: Some("查".repeat(513)),
                ..preset.clone()
            },
            AgentConfig {
                instructions: Some(format!("{}a", "🌍".repeat(2048))),
                ..preset
            },
        ] {
            assert_eq!(
                validate_agents(std::slice::from_mut(&mut invalid), &clis, &[])
                    .unwrap_err()
                    .code,
                "invalid_settings"
            );
        }
    }

    #[test]
    fn agent_overrides_use_static_cli_validation() {
        let clis = Settings::default().clis;
        let mut preset = agent("agt_1", "Review");
        preset.model = Some("  custom-model  ".into());
        preset.reasoning_effort = Some("  ".into());
        validate_agents(std::slice::from_mut(&mut preset), &clis, &[]).unwrap();
        assert_eq!(preset.model.as_deref(), Some("custom-model"));
        assert_eq!(preset.reasoning_effort, None);
        let mut deepseek = AgentConfig {
            cli_id: CliId::Deepseek,
            model: Some("provider/custom".into()),
            reasoning_effort: Some("low".into()),
            ..preset.clone()
        };
        validate_agents(std::slice::from_mut(&mut deepseek), &clis, &[]).unwrap();
        for (cli_id, model, effort, code) in [
            (
                CliId::Codex,
                Some("x".repeat(257)),
                None,
                "invalid_settings",
            ),
            (
                CliId::Codex,
                None,
                Some("hi\ngh".into()),
                "invalid_settings",
            ),
            (
                CliId::Deepseek,
                Some("custom".into()),
                None,
                "invalid_request",
            ),
            (
                CliId::Zcode,
                Some("unknown".into()),
                None,
                "unsupported_model_override",
            ),
            (
                CliId::Zcode,
                None,
                Some("unknown".into()),
                "unsupported_reasoning_effort",
            ),
        ] {
            let mut agents = [AgentConfig {
                cli_id,
                model,
                reasoning_effort: effort,
                ..preset.clone()
            }];
            assert_eq!(
                validate_agents(&mut agents, &clis, &[]).unwrap_err().code,
                code
            );
        }
    }

    #[test]
    fn hermes_agents_cannot_explicitly_select_read_only() {
        let clis = Settings::default().clis;
        let mut preset = agent("agt_hermes", "Hermes reviewer");
        preset.cli_id = CliId::Hermes;
        for enabled in [true, false] {
            preset.enabled = enabled;
            preset.permission = Some(PermissionMode::ReadOnly);
            assert_eq!(
                validate_agents(std::slice::from_mut(&mut preset), &clis, &[])
                    .unwrap_err()
                    .code,
                "unsupported_permission"
            );
        }
        for permission in [None, Some(PermissionMode::AllowEdits)] {
            preset.permission = permission;
            validate_agents(std::slice::from_mut(&mut preset), &clis, &[]).unwrap();
        }
    }

    #[tokio::test]
    async fn tightened_cli_limit_allows_keeping_or_disabling_an_existing_preset() {
        let directory = tempfile::tempdir().unwrap();
        let data_dir = directory.path().to_path_buf();
        let store = crate::storage::Store::open(&data_dir.join("settings.sqlite3"))
            .await
            .unwrap();
        let manager = TaskManager::new(
            store,
            data_dir.clone(),
            Arc::new(service_log::ServiceLog::new(data_dir)),
            ServiceOrigin::Cli,
        );
        let mut settings = manager.settings().await.unwrap();
        let mut preset = agent("agt_1", "Editor");
        preset.permission = Some(PermissionMode::AllowEdits);
        settings.agents.push(preset);
        assert_eq!(
            manager
                .save_settings(settings.clone())
                .await
                .unwrap_err()
                .code,
            "permission_escalation_denied"
        );
        settings.clis[0].permission = PermissionMode::AllowEdits;
        let mut saved = manager.save_settings(settings).await.unwrap();
        saved.clis[0].permission = PermissionMode::ReadOnly;
        let mut tightened = manager.save_settings(saved).await.unwrap();
        assert_eq!(
            tightened.agents[0].permission,
            Some(PermissionMode::AllowEdits)
        );
        tightened.clis[0].enabled = false;
        let mut disabled = manager.save_settings(tightened).await.unwrap();
        disabled.notifications_enabled = true;
        let saved = manager.save_settings(disabled).await.unwrap();
        let mut changed = saved.clone();
        changed.agents[0].name = "New editor".into();
        assert_eq!(
            manager
                .save_settings(changed.clone())
                .await
                .unwrap_err()
                .code,
            "permission_escalation_denied"
        );
        assert_eq!(manager.settings().await.unwrap().revision, saved.revision);
        let mut to_disable = saved;
        to_disable.agents[0].enabled = false;
        let mut disabled = manager.save_settings(to_disable).await.unwrap();
        assert!(!disabled.agents[0].enabled);
        assert_eq!(
            disabled.agents[0].permission,
            Some(PermissionMode::AllowEdits)
        );
        disabled.notifications_enabled = false;
        let persisted = manager.save_settings(disabled).await.unwrap();
        let mut to_enable = persisted.clone();
        to_enable.agents[0].enabled = true;
        assert_eq!(
            manager.save_settings(to_enable).await.unwrap_err().code,
            "permission_escalation_denied"
        );
        let mut fixed = persisted;
        fixed.agents[0].permission = None;
        let mut fixed = manager.save_settings(fixed).await.unwrap();
        fixed.agents[0].permission = Some(PermissionMode::AllowEdits);
        assert_eq!(
            manager.save_settings(fixed).await.unwrap_err().code,
            "permission_escalation_denied"
        );
    }
}
