use super::{
    TaskManager, handoff, inputs,
    registration::{PreparedTask, TaskPreparation},
    validation,
};
use crate::{executables::ExecutableEnvironment, service_log, worktree};
use pivor_core::*;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
};
use tokio::sync::oneshot;

#[cfg(test)]
pub(super) struct AdmissionGate {
    pub keys: Vec<String>,
    pub ready: tokio::sync::mpsc::UnboundedSender<(String, oneshot::Sender<()>)>,
}

enum Origin {
    New,
    Resume(Box<TaskRecord>),
    Handoff(Box<TaskRecord>, TaskHandoff, bool),
}

impl Origin {
    fn previous_turn(&self) -> Option<&TaskRecord> {
        match self {
            Self::Resume(task) => Some(task),
            _ => None,
        }
    }

    fn workspace_source(&self) -> Option<&TaskRecord> {
        match self {
            Self::Resume(task) => Some(task),
            Self::Handoff(task, info, _) if info.workspace == HandoffWorkspace::Source => {
                Some(task)
            }
            _ => None,
        }
    }

    fn handoff(&self) -> Option<&TaskHandoff> {
        match self {
            Self::New => None,
            Self::Resume(task) => task.handoff.as_ref(),
            Self::Handoff(_, info, _) => Some(info),
        }
    }
}

fn validate_target(cli_id: Option<CliId>, agent_id: Option<&AgentId>) -> Result<(), ApiError> {
    if cli_id.is_some() == agent_id.is_some() {
        return Err(ApiError::new(
            "invalid_request",
            "Specify exactly one of cli_id or agent_id",
        ));
    }
    Ok(())
}

fn canonical_dispatch(
    request: &impl serde::Serialize,
    agent_id: Option<&AgentId>,
) -> Result<String, ApiError> {
    if agent_id.is_none() {
        return serde_json::to_string(request).map_err(crate::internal);
    }
    let mut value = serde_json::to_value(request).map_err(crate::internal)?;
    if let Some(fields) = value.as_object_mut() {
        fields.retain(|_, value| !value.is_null());
    }
    serde_json::to_string(&value).map_err(crate::internal)
}

pub(super) struct ResolvedTaskInput {
    pub cli_id: CliId,
    pub agent_id: Option<AgentId>,
    pub agent_name: Option<String>,
    agent_permission: Option<PermissionMode>,
    pub agent_fallback_reason: Option<AgentFallbackReason>,
    pub instructions: Option<String>,
}

impl ResolvedTaskInput {
    pub(super) fn context_summary(cli_id: CliId) -> Self {
        Self {
            cli_id,
            agent_id: None,
            agent_name: None,
            agent_permission: None,
            agent_fallback_reason: None,
            instructions: None,
        }
    }

    fn resolve(
        request: &mut StartTaskRequest,
        origin: &Origin,
        settings: &Settings,
    ) -> Result<Self, ApiError> {
        let previous = origin.previous_turn();
        let lookup = |id: &AgentId| settings.agents.iter().find(|agent| agent.id == *id);
        let (agent, fallback) = if let Some(task) = previous
            && let Some(id) = &task.agent_id
        {
            match lookup(id) {
                None => (None, Some(AgentFallbackReason::Deleted)),
                Some(agent) if !agent.enabled => (None, Some(AgentFallbackReason::Disabled)),
                Some(agent) if agent.cli_id != task.cli_id => {
                    (None, Some(AgentFallbackReason::CliChanged))
                }
                Some(agent) => (Some(agent), None),
            }
        } else if let Some(id) = &request.agent_id {
            let agent = lookup(id).ok_or_else(|| {
                ApiError::new("agent_not_found", "The selected agent does not exist")
            })?;
            if !agent.enabled {
                return Err(ApiError::new(
                    "agent_disabled",
                    "The selected agent is disabled",
                ));
            }
            (Some(agent), None)
        } else {
            (None, None)
        };
        let cli_id = request
            .cli_id
            .or_else(|| agent.map(|agent| agent.cli_id))
            .ok_or_else(|| ApiError::new("invalid_request", "Missing task target"))?;
        if cli_id == CliId::Zcode && previous.is_some() {
            if request.model.is_some() || request.reasoning_effort.is_some() {
                return Err(ApiError::new(
                    "unsupported_capability",
                    "ZCode resumes with the session's model and reasoning level. Start a new session to override them",
                ));
            }
        } else if let Some(agent) = agent {
            request.model = request.model.take().or_else(|| agent.model.clone());
            request.reasoning_effort = request
                .reasoning_effort
                .take()
                .or_else(|| agent.reasoning_effort.clone());
        }
        if matches!(origin, Origin::New) {
            request.worktree = request
                .worktree
                .or_else(|| agent.and_then(|agent| agent.worktree));
        }
        request.cli_id = Some(cli_id);
        request.agent_id = None;
        Ok(Self {
            cli_id,
            agent_id: agent.map(|agent| agent.id.clone()),
            agent_name: agent.map(|agent| agent.name.clone()),
            agent_permission: agent.and_then(|agent| agent.permission),
            agent_fallback_reason: fallback,
            instructions: agent
                .filter(|_| previous.is_none())
                .and_then(|agent| agent.instructions.clone()),
        })
    }
}

fn resolve_permissions(
    config: &mut CliConfig,
    requested: Option<PermissionMode>,
    input: &ResolvedTaskInput,
    origin: &Origin,
    settings_revision: u32,
) -> Result<PermissionContext, ApiError> {
    let configured = config.permission;
    let previous_permission = origin.previous_turn().and_then(|task| task.permission);
    let (permission, source) = match requested {
        Some(value) => (value, PermissionSource::Request),
        None if origin.handoff().is_some() => {
            (PermissionMode::ReadOnly, PermissionSource::HandoffDefault)
        }
        None if input.agent_fallback_reason.is_some()
            && previous_permission == Some(PermissionMode::ReadOnly) =>
        {
            (PermissionMode::ReadOnly, PermissionSource::ResumeFallback)
        }
        None => match input.agent_permission {
            Some(value) => (value, PermissionSource::Agent),
            None => (configured, PermissionSource::Settings),
        },
    };
    if configured == PermissionMode::ReadOnly && permission == PermissionMode::AllowEdits {
        return Err(ApiError::new(
            "permission_escalation_denied",
            "A task cannot grant additional permissions. Enable edits for this CLI in Pivor settings first",
        ));
    }
    if permission == PermissionMode::ReadOnly
        && let Some(restriction) = crate::adapters::read_only_restriction(config.id)
    {
        return Err(ApiError::new("unsupported_permission", restriction));
    }
    config.permission = permission;
    Ok(PermissionContext {
        configured,
        requested,
        agent_permission: input.agent_permission,
        source,
        settings_revision,
        previous_permission,
        native_mode: crate::adapters::native_mode(config),
        codex_sandbox: crate::adapters::sandbox_summary(config),
    })
}

struct Submission {
    handoff_context: Option<handoff::PreparedHandoffContext>,
    summary: Option<Result<handoff::summary::PreparedSummary, ContextSummaryReason>>,
    input: ResolvedTaskInput,
    permission_context: PermissionContext,
    request: StartTaskRequest,
    validator: Option<jsonschema::Validator>,
    origin: Origin,
    canonical_request: String,
    settings: Settings,
    config: CliConfig,
    environment: Arc<ExecutableEnvironment>,
    cwd: PathBuf,
    execution_cwd: PathBuf,
    existing_worktree: Option<String>,
    original_root: Option<PathBuf>,
    worktree_revision: u64,
}

impl TaskManager {
    pub async fn start(&self, request: StartTaskRequest) -> Result<TaskRecord, ApiError> {
        tokio::select! {
            biased;
            _ = self.0.stopping.cancelled() => Err(Self::stopping_error()),
            result = self.start_with_session(request, Origin::New, None) => result,
        }
    }

    pub async fn resume(&self, request: ResumeTaskRequest) -> Result<TaskRecord, ApiError> {
        tokio::select! {
            biased;
            _ = self.0.stopping.cancelled() => Err(Self::stopping_error()),
            result = self.prepare_resume(request) => result,
        }
    }

    pub async fn handoff(&self, request: HandoffTaskRequest) -> Result<TaskRecord, ApiError> {
        tokio::select! {
            biased;
            _ = self.0.stopping.cancelled() => Err(Self::stopping_error()),
            result = self.prepare_handoff(request) => result,
        }
    }

    async fn replay(
        &self,
        key: Option<&str>,
        canonical_request: &str,
    ) -> Result<Option<TaskRecord>, ApiError> {
        if key.is_none() {
            return Ok(None);
        }
        let _guard = self.0.starts.lock().await;
        self.replay_registered(key, canonical_request).await
    }

    async fn replay_registered(
        &self,
        key: Option<&str>,
        canonical_request: &str,
    ) -> Result<Option<TaskRecord>, ApiError> {
        let Some(key) = key else {
            return Ok(None);
        };
        if let Some(record) = self
            .0
            .store
            .idempotent_task(Some(key.to_owned()), canonical_request.to_owned())
            .await?
        {
            let task = self
                .task_of_kind(&record.id, Some(TaskKind::Standard))
                .await?;
            return Ok(Some(task));
        }
        Ok(None)
    }

    async fn prepare_handoff(
        &self,
        mut request: HandoffTaskRequest,
    ) -> Result<TaskRecord, ApiError> {
        validate_target(request.cli_id, request.agent_id.as_ref())?;
        inputs::normalize_files(&mut request.files)?;
        inputs::validate_schema_size(request.output_schema.as_ref())?;
        let canonical = canonical_dispatch(&request, request.agent_id.as_ref())?;
        if let Some(task) = self
            .replay(request.idempotency_key.as_deref(), &canonical)
            .await?
        {
            return Ok(self.dispatch_receipt(task, false));
        }
        let source = self.handoff_source(&request.source_task_id).await?;
        let info = handoff::details(&source, &request)?;
        let enhanced = request.history_scope.is_some()
            || request.include_steps.is_some()
            || request.include_diff_stats.is_some();
        self.start_with_session(
            StartTaskRequest {
                cli_id: request.cli_id,
                agent_id: request.agent_id,
                cwd: source.cwd.clone(),
                worktree: None,
                prompt: request.prompt,
                files: request.files,
                output_schema: request.output_schema,
                idempotency_key: request.idempotency_key,
                timeout_secs: request.timeout_secs,
                model: request.model,
                reasoning_effort: request.reasoning_effort,
                permission: request.permission,
                caller: request.caller,
            },
            Origin::Handoff(Box::new(source), info, enhanced),
            Some(canonical),
        )
        .await
    }

    async fn prepare_resume(&self, mut request: ResumeTaskRequest) -> Result<TaskRecord, ApiError> {
        inputs::normalize_files(&mut request.files)?;
        inputs::validate_schema_size(request.output_schema.as_ref())?;
        let canonical_request = serde_json::to_string(&request).map_err(crate::internal)?;
        if let Some(task) = self
            .replay(request.idempotency_key.as_deref(), &canonical_request)
            .await?
        {
            return Ok(self.dispatch_receipt(task, false));
        }
        let previous = self.resumable_task(&request.task_id).await?;
        self.start_with_session(
            StartTaskRequest {
                cli_id: Some(previous.cli_id),
                agent_id: None,
                cwd: previous.cwd.clone(),
                worktree: None,
                prompt: request.prompt,
                files: request.files,
                output_schema: request.output_schema,
                idempotency_key: request.idempotency_key,
                timeout_secs: request.timeout_secs,
                model: request.model,
                reasoning_effort: request.reasoning_effort,
                permission: request.permission,
                caller: request.caller,
            },
            Origin::Resume(Box::new(previous)),
            Some(canonical_request),
        )
        .await
    }

    pub(super) fn stopping_error() -> ApiError {
        ApiError::new("service_stopping", "The background service is stopping")
    }

    async fn resumable_task(&self, task_id: &str) -> Result<TaskRecord, ApiError> {
        let previous = self.task_of_kind(task_id, Some(TaskKind::Standard)).await?;
        if let Some(policy) = crate::adapters::unconfirmed_task_execution(&previous) {
            return Err(ApiError::new(
                "session_outcome_unknown",
                policy.resume_message,
            ));
        }
        if !previous.state.is_terminal() {
            return Err(ApiError::new(
                "session_busy",
                "Wait for the previous turn to finish before resuming",
            ));
        }
        let session_id = previous
            .provider_session_id
            .as_ref()
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| {
                ApiError::new(
                    "session_unavailable",
                    "This task has no native session ID to resume",
                )
            })?;
        if let Some(latest) = self
            .0
            .store
            .latest_session_task(previous.cli_id, session_id.clone())
            .await?
            && latest.id != previous.id
        {
            return Err(ApiError::new(
                if latest.state.is_terminal() {
                    "session_advanced"
                } else {
                    "session_busy"
                },
                format!(
                    "The session has newer turns. Use the latest task ID: {}",
                    latest.id
                ),
            ));
        }
        Ok(previous)
    }

    async fn start_with_session(
        &self,
        mut request: StartTaskRequest,
        origin: Origin,
        canonical_request: Option<String>,
    ) -> Result<TaskRecord, ApiError> {
        if !self.accepting_tasks() {
            return Err(Self::stopping_error());
        }
        if matches!(origin, Origin::New) {
            validate_target(request.cli_id, request.agent_id.as_ref())?;
            inputs::normalize_files(&mut request.files)?;
            inputs::validate_schema_size(request.output_schema.as_ref())?;
        }
        if request
            .model
            .as_deref()
            .is_some_and(|value| !crate::models::valid_override(value))
            || request
                .reasoning_effort
                .as_deref()
                .is_some_and(|value| !crate::models::valid_override(value))
        {
            return Err(ApiError::new(
                "invalid_request",
                "Model and reasoning effort must be 1 to 256 bytes long and contain no control characters",
            ));
        }
        if request.prompt.trim().is_empty() || request.prompt.len() > MAX_INPUT_BYTES {
            return Err(ApiError::new(
                "invalid_request",
                "The task prompt must be between 1 byte and 64 KiB",
            ));
        }
        if request
            .timeout_secs
            .is_some_and(|value| !super::TASK_INACTIVITY_SECS.contains(&value))
            || request
                .idempotency_key
                .as_ref()
                .is_some_and(|key| key.is_empty() || key.len() > 128)
        {
            return Err(ApiError::new(
                "invalid_request",
                "The inactivity timeout must be 1 to 86400 seconds and the idempotency key must be 1 to 128 bytes",
            ));
        }
        if !Path::new(&request.cwd).is_absolute() {
            return Err(ApiError::new(
                "invalid_workspace",
                "The task working directory must be an absolute path",
            ));
        }
        let cwd = std::fs::canonicalize(&request.cwd).map_err(|_| {
            ApiError::new(
                "invalid_workspace",
                "The task working directory does not exist",
            )
        })?;
        if origin.handoff().is_some() && cwd != Path::new(&request.cwd) {
            return Err(ApiError::new(
                "invalid_workspace",
                "The original working directory has changed",
            ));
        }
        if !cwd.is_dir() {
            return Err(ApiError::new(
                "invalid_workspace",
                "The task working path must be a directory",
            ));
        }
        request.cwd = cwd.to_string_lossy().into_owned();
        let canonical_request = match canonical_request {
            Some(value) => value,
            None => {
                let canonical = canonical_dispatch(&request, request.agent_id.as_ref())?;
                if let Some(task) = self
                    .replay(request.idempotency_key.as_deref(), &canonical)
                    .await?
                {
                    return Ok(self.dispatch_receipt(task, false));
                }
                canonical
            }
        };
        let (settings, worktree_revision) = {
            let _guard = self.0.starts.lock().await;
            (
                self.settings().await?,
                self.0.worktree_revision.load(Ordering::Relaxed),
            )
        };
        if settings.restrict_workspaces
            && !settings
                .workspaces
                .iter()
                .any(|root| cwd.starts_with(Path::new(root)))
        {
            return Err(ApiError::new(
                "workspace_denied",
                "Working directory restrictions are enabled. Add this directory in Settings or turn off the restriction",
            ));
        }
        let input = ResolvedTaskInput::resolve(&mut request, &origin, &settings)?;
        if request.reasoning_effort.is_some()
            && !crate::adapters::supports_reasoning_override(input.cli_id)
        {
            return Err(ApiError::new(
                "unsupported_capability",
                "This CLI does not support per-task reasoning effort. Omit reasoning_effort",
            ));
        }
        if request.model.is_some() && !crate::adapters::supports_model_override(input.cli_id) {
            return Err(ApiError::new(
                "unsupported_model_override",
                "This CLI entry point does not support model overrides",
            ));
        }
        let validator = request
            .output_schema
            .as_ref()
            .map(validation::compile)
            .transpose()?;
        let mut config = settings
            .clis
            .iter()
            .find(|cli| cli.id == input.cli_id)
            .cloned()
            .ok_or_else(|| ApiError::new("cli_unavailable", "This CLI is disabled"))?;
        if config.interactive_approval && !crate::adapters::supports_approval(config.id) {
            return Err(ApiError::new(
                "unsupported_capability",
                "This CLI does not support interactive approval",
            ));
        }
        if config.id == CliId::Deepseek
            && let Some(previous) = origin.previous_turn()
            && previous.interactive_approval != config.interactive_approval
        {
            let setting = if previous.interactive_approval {
                "Enable"
            } else {
                "Disable"
            };
            return Err(ApiError::new(
                "deepseek_channel_mismatch",
                format!(
                    "{setting} interactive approval for DeepSeek to resume this session, or start a new session or handoff with the current setting"
                ),
            ));
        }
        if request.output_schema.is_some() && !crate::adapters::supports_output_schema(&config) {
            return Err(ApiError::new(
                "unsupported_capability",
                if config.interactive_approval {
                    "This CLI cannot enforce output_schema during interactive approval. Omit output_schema or choose a compatible CLI"
                } else {
                    "This CLI does not support output_schema"
                },
            ));
        }
        if !config.enabled {
            return Err(ApiError::new("cli_unavailable", "This CLI is disabled"));
        }
        let permission_context = resolve_permissions(
            &mut config,
            request.permission,
            &input,
            &origin,
            settings.revision,
        )?;
        inputs::validate_known_input(
            &request.prompt,
            request.files.as_deref(),
            input.instructions.as_deref(),
        )?;
        let existing_worktree = origin
            .workspace_source()
            .and_then(|task| task.worktree_path.clone());
        let (execution_cwd, original_root) = if let Some(path) = existing_worktree.clone() {
            let original_cwd = cwd.clone();
            let data_dir = self.0.data_dir.clone();
            let shared_task = origin
                .workspace_source()
                .filter(|_| origin.handoff().is_some())
                .cloned();
            let (execution_cwd, original_root) = crate::service_log::spawn_blocking(move || {
                if let Some(task) = shared_task {
                    worktree::SessionWorktree::open(&data_dir, &task)?.check_branch()?;
                }
                worktree::resolve_existing_worktree(&path, &original_cwd)
            })
            .await
            .map_err(crate::internal)?
            .inspect_err(|error| {
                service_log::record(
                    ServiceLogLevel::Warn,
                    "service/worktree",
                    "Could not use the task's Git worktree",
                    origin
                        .workspace_source()
                        .map(|task| format!("{} | {}", service_log::task_detail(task), error.code)),
                );
            })?;
            (execution_cwd, Some(original_root))
        } else {
            (cwd.clone(), None)
        };
        if config.id == CliId::Zcode && origin.previous_turn().is_some() {
            config.model = None;
            config.reasoning_effort = None;
        } else {
            config.model = request.model.clone().or(config.model);
            request.reasoning_effort = request.reasoning_effort.or(config.reasoning_effort.clone());
        }
        crate::adapters::validate_model_settings(
            config.id,
            config.model.as_deref(),
            request.reasoning_effort.as_deref(),
        )?;
        let environment = self.executable_environment(false).await;
        if config.id == CliId::Deepseek {
            config.model = self
                .0
                .models
                .resolve_deepseek_model(
                    &config.executable,
                    &environment,
                    config.model.as_deref(),
                    request.reasoning_effort.as_deref(),
                )
                .await?;
        } else if let Some(effort) = &request.reasoning_effort
            && config.id != CliId::Zcode
        {
            let catalog = self
                .0
                .models
                .query(config.id, &config.executable, &environment, false, None)
                .await?;
            let selected = config.model.as_deref().or_else(|| {
                if origin.previous_turn().is_none() {
                    catalog.default_model.as_deref()
                } else {
                    None
                }
            });
            let allowed = selected
                .and_then(|id| catalog.models.iter().find(|model| model.id == id))
                .map(|model| &model.reasoning_efforts)
                .unwrap_or(&catalog.reasoning_efforts);
            if !allowed.contains(effort) {
                return Err(ApiError::new(
                    "unsupported_reasoning_effort",
                    "The CLI or selected model does not advertise this reasoning effort. Refresh the model list and choose again",
                ));
            }
        }
        let executable = environment
            .resolve(config.id, &config.executable)
            .ok_or_else(|| {
                ApiError::new(
                    "cli_unavailable",
                    format!("CLI not found: {}", config.executable),
                )
            })?;
        environment
            .check_startup(config.id, &executable)
            .await
            .map_err(|reason| {
                service_log::record(
                    ServiceLogLevel::Warn,
                    "service/process",
                    "CLI startup check failed",
                    Some(format!("cli_id={:?} | code=cli_startup_failed", config.id)),
                );
                ApiError::new(
                    "cli_startup_failed",
                    format!(
                        "CLI startup check failed: {reason}. Executable: {}",
                        executable.display()
                    ),
                )
            })?;
        if request.output_schema.is_some() && !config.interactive_approval {
            crate::adapters::check_output_schema(
                config.id,
                &executable,
                &environment,
                origin.previous_turn().is_some(),
            )
            .await?;
        }
        config.executable = executable.to_string_lossy().into_owned();
        let handoff_context = match &origin {
            Origin::Handoff(source, info, enhanced) => Some(
                handoff::prepare_context(
                    self,
                    source,
                    info,
                    *enhanced,
                    settings.context_summary.enabled,
                )
                .await?,
            ),
            _ => None,
        };
        let summary = if let Some(context) = &handoff_context {
            Some(
                handoff::summary::prepare_summary(
                    context,
                    &settings,
                    &environment,
                    &self.0.models,
                    &self.0.data_dir,
                    self.summary_timeout(),
                    inputs::handoff_budget(&request, input.instructions.as_deref())?,
                )
                .await,
            )
        } else {
            None
        };
        let submission = Submission {
            handoff_context,
            summary,
            input,
            permission_context,
            request,
            validator,
            origin,
            canonical_request,
            settings,
            config,
            environment,
            cwd,
            execution_cwd,
            existing_worktree,
            original_root,
            worktree_revision,
        };
        let (receipt, submitted) = oneshot::channel();
        let manager = self.clone();
        {
            let _guard = self.0.starts.lock().await;
            if self.0.stopping.is_cancelled() {
                return Err(Self::stopping_error());
            }
            self.0
                .submissions
                .spawn(service_log::CURRENT.scope(self.0.log.clone(), async move {
                    let result = manager.commit_submission(submission).await;
                    let _ = receipt.send(result);
                }));
        }
        submitted.await.map_err(crate::internal)?
    }

    async fn commit_submission(&self, submission: Submission) -> Result<TaskRecord, ApiError> {
        if self.0.stopping.is_cancelled() {
            return Err(Self::stopping_error());
        }
        let Submission {
            handoff_context,
            summary,
            input,
            permission_context,
            mut request,
            validator,
            origin,
            canonical_request,
            settings,
            config,
            environment,
            cwd,
            execution_cwd,
            existing_worktree,
            original_root,
            worktree_revision,
        } = submission;
        let id = uuid::Uuid::new_v4().to_string();
        let should_use_default_worktree = matches!(origin, Origin::New)
            && request.worktree.is_none()
            && settings.default_worktree
            && config.permission == PermissionMode::AllowEdits;
        let should_prepare_worktree = request.worktree == Some(true) || should_use_default_worktree;
        let prepared = if should_prepare_worktree {
            let data_dir = self.0.data_dir.clone();
            let session_id = id.clone();
            let original_cwd = cwd.clone();
            let use_default = should_use_default_worktree;
            crate::service_log::spawn_blocking(move || {
                if use_default && !worktree::has_commit(&original_cwd) {
                    Ok(None)
                } else {
                    worktree::prepare_worktree(&data_dir, &session_id, &original_cwd).map(Some)
                }
            })
            .await
            .map_err(crate::internal)?
            .inspect_err(|error| {
                service_log::record(
                    ServiceLogLevel::Warn,
                    "service/worktree",
                    "Could not create a Git worktree for the task",
                    Some(format!(
                        "task_id={id} | cli_id={:?} | {}",
                        input.cli_id, error.code
                    )),
                );
            })?
        } else {
            None
        };
        let execution_cwd = prepared
            .as_ref()
            .map_or(execution_cwd, |tree| tree.execution_cwd.clone());
        let (worktree_path, worktree_branch) = match &prepared {
            Some(tree) => (
                Some(tree.worktree_root.to_string_lossy().into_owned()),
                Some(tree.branch.clone()),
            ),
            None => (
                existing_worktree,
                origin
                    .workspace_source()
                    .and_then(|task| task.worktree_branch.clone()),
            ),
        };
        let original_root = prepared
            .as_ref()
            .map(|tree| &tree.original_root)
            .or(original_root.as_ref());
        let discard = |tree| {
            let data_dir = self.0.data_dir.clone();
            let cwd = cwd.clone();
            crate::service_log::spawn_blocking(move || {
                worktree::discard_worktree(&data_dir, tree, &cwd);
            })
        };
        request.files = match inputs::resolve_files(
            request.files.as_deref(),
            &execution_cwd,
            worktree_path.as_deref().map_or(&execution_cwd, Path::new),
            original_root.map(PathBuf::as_path),
        )
        .and_then(|files| {
            if files != request.files {
                inputs::validate_known_input(
                    &request.prompt,
                    files.as_deref(),
                    input.instructions.as_deref(),
                )?;
            }
            Ok(files)
        }) {
            Ok(files) => files,
            Err(error) => {
                if let Some(tree) = prepared {
                    discard(tree).await.map_err(crate::internal)?;
                }
                return Err(error);
            }
        };
        #[cfg(test)]
        self.wait_before_admission(request.idempotency_key.as_deref(), &id)
            .await;
        let guard = self.0.starts.lock().await;
        let checked = self
            .recheck_submission(
                &request,
                &canonical_request,
                &settings,
                &origin,
                worktree_revision,
                handoff_context.as_ref(),
            )
            .await;
        let existing = match checked {
            Ok(existing) => existing,
            Err(error) => {
                drop(guard);
                if let Some(tree) = prepared {
                    discard(tree).await.map_err(crate::internal)?;
                }
                return Err(error);
            }
        };
        if let Some(record) = existing {
            drop(guard);
            if let Some(tree) = prepared {
                discard(tree).await.map_err(crate::internal)?;
            }
            return Ok(self.dispatch_receipt(record, false));
        }
        let target = PreparedTask::new(TaskPreparation {
            id,
            previous: origin.previous_turn(),
            handoff: origin.handoff().cloned(),
            worktree_path,
            worktree_branch,
            permission_context,
            input,
            config,
            request,
            execution_cwd,
            environment,
            validator,
            handoff_context,
            settings: &settings,
        });
        let plan = self.submission_plan(target, summary, &settings);
        let registered = self.register_plan(plan, canonical_request, &settings).await;
        drop(guard);
        if !matches!(registered, Ok((_, true)))
            && let Some(tree) = prepared
        {
            discard(tree).await.map_err(crate::internal)?;
        }
        let (record, created) = registered?;
        Ok(self.dispatch_receipt(record, created))
    }

    async fn recheck_submission(
        &self,
        request: &StartTaskRequest,
        canonical_request: &str,
        settings: &Settings,
        origin: &Origin,
        worktree_revision: u64,
        handoff_context: Option<&handoff::PreparedHandoffContext>,
    ) -> Result<Option<TaskRecord>, ApiError> {
        if !self.accepting_tasks() {
            return Err(Self::stopping_error());
        }
        if let Some(task) = self
            .replay_registered(request.idempotency_key.as_deref(), canonical_request)
            .await?
        {
            return Ok(Some(task));
        }
        let current = self.settings().await?;
        if serde_json::to_value(&current).map_err(crate::internal)?
            != serde_json::to_value(settings).map_err(crate::internal)?
        {
            return Err(ApiError::new(
                "settings_changed",
                "Settings changed while preparing this task. Retry with the current settings",
            ));
        }
        match origin {
            Origin::New => {}
            Origin::Resume(previous) => {
                self.resumable_task(&previous.id).await?;
            }
            Origin::Handoff(source, _, _) => {
                self.handoff_source(&source.id).await?;
                if let Some(context) = handoff_context {
                    context.recheck_upstream(self, &source.session_id).await?;
                }
            }
        }
        if origin
            .workspace_source()
            .is_some_and(|task| task.worktree_path.is_some())
            && self.0.worktree_revision.load(Ordering::Relaxed) != worktree_revision
        {
            return Err(ApiError::new(
                "worktree_changed",
                "A session worktree changed while preparing this task. Retry after checking its current state",
            ));
        }
        Ok(None)
    }

    #[cfg(test)]
    async fn wait_before_admission(&self, key: Option<&str>, id: &str) {
        let ready = self
            .0
            .admission_gate
            .lock()
            .await
            .as_ref()
            .and_then(|gate| {
                key.filter(|key| gate.keys.iter().any(|expected| expected == key))
                    .map(|_| gate.ready.clone())
            });
        if let Some(ready) = ready {
            let (release, released) = oneshot::channel();
            if ready.send((id.into(), release)).is_ok() {
                let _ = released.await;
            }
        }
    }

    fn dispatch_receipt(&self, mut record: TaskRecord, created: bool) -> TaskRecord {
        record.dispatch_created = Some(created);
        if record.interactive_approval {
            return record;
        }
        record.wait_command = crate::ipc::prepare_task(&self.0.data_dir, &record.id);
        if record.wait_command.is_some()
            && record.state.is_terminal()
            && !crate::ipc::mark_done(&self.0.data_dir, &record)
        {
            record.wait_command = None;
        }
        record
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn legacy_turn() -> TaskRecord {
        serde_json::from_str(include_str!(
            "../../../core/tests/fixtures/legacy-task.json"
        ))
        .unwrap()
    }

    fn request() -> StartTaskRequest {
        serde_json::from_value(json!({"cli_id":"codex","cwd":"/workspace","prompt":"run"})).unwrap()
    }

    fn cli(id: CliId, permission: PermissionMode) -> CliConfig {
        let mut config = Settings::default()
            .clis
            .into_iter()
            .find(|cli| cli.id == id)
            .unwrap();
        config.permission = permission;
        config
    }

    fn handoff_info() -> TaskHandoff {
        serde_json::from_value(json!({
            "source_task_id": "source",
            "source_session_id": "source-session",
            "source_cli_id": "codex",
            "workspace": "source",
            "include_prompt": false,
            "include_output": false,
            "include_changes": false
        }))
        .unwrap()
    }

    fn preset(cli_id: CliId, permission: Option<PermissionMode>) -> AgentConfig {
        AgentConfig {
            id: AgentId("agt_rules".into()),
            name: "Rules".into(),
            cli_id,
            enabled: true,
            description: None,
            model: None,
            reasoning_effort: None,
            permission,
            worktree: None,
            instructions: None,
        }
    }

    #[test]
    fn permission_precedence_preserves_handoff_and_fallback() {
        use PermissionMode::{AllowEdits, ReadOnly};
        let mut task = legacy_turn();
        task.permission = Some(ReadOnly);
        let mut input = ResolvedTaskInput::context_summary(CliId::Codex);
        input.agent_permission = Some(AllowEdits);
        input.agent_fallback_reason = Some(AgentFallbackReason::Deleted);
        let fallback = Origin::Resume(Box::new(task.clone()));
        let handoff = Origin::Handoff(Box::new(task), handoff_info(), false);
        for (origin, requested, expected, source) in [
            (
                &handoff,
                Some(AllowEdits),
                AllowEdits,
                PermissionSource::Request,
            ),
            (&handoff, None, ReadOnly, PermissionSource::HandoffDefault),
            (
                &fallback,
                Some(AllowEdits),
                AllowEdits,
                PermissionSource::Request,
            ),
            (&fallback, None, ReadOnly, PermissionSource::ResumeFallback),
            (&Origin::New, None, AllowEdits, PermissionSource::Agent),
        ] {
            let mut config = cli(CliId::Codex, AllowEdits);
            let context = resolve_permissions(&mut config, requested, &input, origin, 17).unwrap();
            assert_eq!(context.source, source);
            assert_eq!(context.configured, AllowEdits);
            assert_eq!(context.settings_revision, 17);
            assert_eq!(config.permission, expected);
        }
    }

    #[test]
    fn resume_without_agent_fallback_uses_current_defaults() {
        use PermissionMode::{AllowEdits, ReadOnly};
        let mut previous = legacy_turn();
        previous.permission = Some(ReadOnly);
        let mut agent = preset(CliId::Codex, Some(AllowEdits));
        previous.agent_id = Some(agent.id.clone());
        agent.instructions = Some("Only on the first turn".into());
        let origin = Origin::Resume(Box::new(previous));
        let settings = Settings {
            agents: vec![agent.clone()],
            ..Settings::default()
        };
        let input = ResolvedTaskInput::resolve(&mut request(), &origin, &settings).unwrap();
        assert_eq!(input.agent_id, Some(agent.id));
        assert!(input.agent_fallback_reason.is_none());
        assert!(input.instructions.is_none());
        let mut config = cli(CliId::Codex, AllowEdits);
        let context = resolve_permissions(&mut config, None, &input, &origin, 2).unwrap();
        assert_eq!(context.previous_permission, Some(ReadOnly));
        assert_eq!(context.source, PermissionSource::Agent);
        assert_eq!(config.permission, AllowEdits);

        let mut settings = settings;
        settings.agents[0].permission = None;
        let input = ResolvedTaskInput::resolve(&mut request(), &origin, &settings).unwrap();
        let context = resolve_permissions(&mut config, None, &input, &origin, 3).unwrap();
        assert_eq!(context.source, PermissionSource::Settings);
        assert_eq!(config.permission, AllowEdits);
    }

    #[test]
    fn legacy_missing_permission_does_not_imply_read_only() {
        let mut previous = legacy_turn();
        previous.agent_id = Some(preset(CliId::Codex, None).id);
        let origin = Origin::Resume(Box::new(previous));
        let input =
            ResolvedTaskInput::resolve(&mut request(), &origin, &Settings::default()).unwrap();
        assert_eq!(
            input.agent_fallback_reason,
            Some(AgentFallbackReason::Deleted)
        );
        let mut config = cli(CliId::Codex, PermissionMode::AllowEdits);
        let context = resolve_permissions(&mut config, None, &input, &origin, 2).unwrap();
        assert_eq!(context.previous_permission, None);
        assert_eq!(context.source, PermissionSource::Settings);
        assert_eq!(config.permission, PermissionMode::AllowEdits);
    }

    #[test]
    fn agent_permission_never_exceeds_the_cli_limit() {
        let agent = preset(CliId::Codex, Some(PermissionMode::AllowEdits));
        let mut request = request();
        request.cli_id = None;
        request.agent_id = Some(agent.id.clone());
        let settings = Settings {
            agents: vec![agent],
            ..Settings::default()
        };
        let input = ResolvedTaskInput::resolve(&mut request, &Origin::New, &settings).unwrap();
        let mut config = cli(CliId::Codex, PermissionMode::ReadOnly);
        let error = resolve_permissions(&mut config, None, &input, &Origin::New, 1).unwrap_err();
        assert_eq!(error.code, "permission_escalation_denied");
        let context = resolve_permissions(
            &mut config,
            Some(PermissionMode::ReadOnly),
            &input,
            &Origin::New,
            1,
        )
        .unwrap();
        assert_eq!(context.source, PermissionSource::Request);
        assert_eq!(config.permission, PermissionMode::ReadOnly);
    }

    #[test]
    fn handoff_resume_cannot_inherit_previous_write_permission() {
        let mut previous = legacy_turn();
        previous.permission = Some(PermissionMode::AllowEdits);
        previous.handoff = Some(handoff_info());
        let origin = Origin::Resume(Box::new(previous));
        let mut config = cli(CliId::Codex, PermissionMode::AllowEdits);
        let input = ResolvedTaskInput::context_summary(CliId::Codex);
        let context = resolve_permissions(&mut config, None, &input, &origin, 1).unwrap();
        assert_eq!(
            context.previous_permission,
            Some(PermissionMode::AllowEdits)
        );
        assert_eq!(context.source, PermissionSource::HandoffDefault);
        assert_eq!(config.permission, PermissionMode::ReadOnly);
    }

    #[test]
    fn zcode_resume_distinguishes_explicit_and_preset_overrides() {
        let mut agent = preset(CliId::Zcode, None);
        agent.model = Some("preset-model".into());
        agent.reasoning_effort = Some("high".into());
        let mut previous = legacy_turn();
        previous.cli_id = CliId::Zcode;
        previous.agent_id = Some(agent.id.clone());
        let origin = Origin::Resume(Box::new(previous));
        let settings = Settings {
            agents: vec![agent.clone()],
            ..Settings::default()
        };
        let mut request = request();
        request.cli_id = Some(CliId::Zcode);
        let input = ResolvedTaskInput::resolve(&mut request, &origin, &settings).unwrap();
        assert_eq!(input.agent_id, Some(agent.id));
        assert_eq!((request.model, request.reasoning_effort), (None, None));
        for (model, effort) in [(Some("explicit"), None), (None, Some("high"))] {
            request.model = model.map(str::to_owned);
            request.reasoning_effort = effort.map(str::to_owned);
            let error = ResolvedTaskInput::resolve(&mut request, &origin, &settings)
                .err()
                .unwrap();
            assert_eq!(error.code, "unsupported_capability");
            assert!(error.message.contains("ZCode resumes with the session"));
        }
    }

    #[tokio::test]
    async fn capability_errors_keep_their_current_precedence() {
        let directory = tempfile::tempdir().unwrap();
        let data = directory.path().canonicalize().unwrap();
        let store = crate::storage::Store::open(&data.join("pivor.sqlite3"))
            .await
            .unwrap();
        let manager = TaskManager::new(
            store.clone(),
            data.clone(),
            Arc::new(service_log::ServiceLog::new(data.clone())),
            ServiceOrigin::Cli,
        );
        let mut request = request();
        request.cwd = data.display().to_string();
        request.cli_id = Some(CliId::Hermes);
        request.reasoning_effort = Some("high".into());
        request.model = Some("".into());
        request.output_schema = Some(json!({"type":"unknown"}));
        let error = manager.start(request.clone()).await.unwrap_err();
        assert_eq!(error.code, "invalid_request");
        assert!(error.message.contains("Model and reasoning effort"));
        request.model = None;
        request.reasoning_effort = None;
        let error = manager.start(request.clone()).await.unwrap_err();
        assert_eq!(error.code, "invalid_request");
        assert!(error.message.contains("Invalid output_schema"));
        request.output_schema = Some(json!({"type":"object"}));
        let error = manager.start(request.clone()).await.unwrap_err();
        assert_eq!(error.code, "unsupported_capability");
        assert!(error.message.contains("output_schema"));
        request.output_schema = None;
        assert_eq!(
            manager.start(request).await.unwrap_err().code,
            "cli_unavailable"
        );
        assert!(store.task_ids().await.unwrap().is_empty());
    }

    #[test]
    fn canonical_requests_preserve_legacy_and_agent_shapes() {
        let direct = r#"{"cli_id":"codex","cwd":"/workspace","prompt":"run","idempotency_key":"key","timeout_secs":null}"#;
        let mut start: StartTaskRequest = serde_json::from_str(direct).unwrap();
        assert_eq!(canonical_dispatch(&start, None).unwrap(), direct);
        let agent = preset(CliId::Codex, None).id;
        start.cli_id = None;
        start.agent_id = Some(agent.clone());
        assert_eq!(
            canonical_dispatch(&start, Some(&agent)).unwrap(),
            r#"{"agent_id":"agt_rules","cwd":"/workspace","idempotency_key":"key","prompt":"run"}"#
        );
        let handoff: HandoffTaskRequest = serde_json::from_value(json!({
            "source_task_id": "previous", "agent_id": agent, "prompt":"run", "idempotency_key":"key"
        }))
        .unwrap();
        assert_eq!(
            canonical_dispatch(&handoff, handoff.agent_id.as_ref()).unwrap(),
            r#"{"agent_id":"agt_rules","idempotency_key":"key","prompt":"run","source_task_id":"previous"}"#
        );
    }
}
