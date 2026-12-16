use super::{Active, TaskManager, execution::ExecutionRequest, handoff, inputs, validation};
use crate::{executables::ExecutableEnvironment, scheduler::ScheduledTask, service_log, worktree};
use pivor_core::*;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::{Mutex, Notify, oneshot};
use tokio_util::sync::CancellationToken;

enum Origin {
    New,
    Resume(Box<TaskRecord>),
    Handoff(Box<TaskRecord>, TaskHandoff),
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
            Self::Handoff(task, info) if info.workspace == HandoffWorkspace::Source => Some(task),
            _ => None,
        }
    }

    fn handoff(&self) -> Option<&TaskHandoff> {
        match self {
            Self::New => None,
            Self::Resume(task) => task.handoff.as_ref(),
            Self::Handoff(_, info) => Some(info),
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

struct ResolvedTaskInput {
    cli_id: CliId,
    agent_id: Option<AgentId>,
    agent_name: Option<String>,
    agent_permission: Option<PermissionMode>,
    agent_fallback_reason: Option<AgentFallbackReason>,
    instructions: Option<String>,
}

impl ResolvedTaskInput {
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
        let Some(key) = key else {
            return Ok(None);
        };
        if let Some(record) = self
            .0
            .store
            .idempotent_task(Some(key.to_owned()), canonical_request.to_owned())
            .await?
        {
            let task = self.task(&record.id).await?;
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
            Origin::Handoff(Box::new(source), info),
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
        let previous = self.task(task_id).await?;
        if previous.state == TaskState::Interrupted
            && let Some(policy) = crate::adapters::unconfirmed_execution(previous.cli_id)
        {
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
        if request.prompt.trim().is_empty() || request.prompt.len() > MAX_OUTPUT_BYTES {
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
        if let Some(effort) = &request.reasoning_effort
            && config.id != CliId::Zcode
        {
            let catalog = self
                .0
                .models
                .query(config.id, &config.executable, &environment, false)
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
        if self.active_count().await >= 32 {
            return Err(ApiError::new(
                "queue_full",
                "The limit of 32 queued and running tasks has been reached",
            ));
        }
        let submission = Submission {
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
        let guard = self.0.starts.lock().await;
        let checked = self
            .recheck_submission(
                &request,
                &canonical_request,
                &settings,
                &origin,
                worktree_revision,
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
        let now = crate::now();
        request.caller = request.caller.and_then(|value| {
            let trimmed: String = value
                .trim()
                .chars()
                .filter(|character| !character.is_control())
                .take(64)
                .collect();
            (!trimmed.is_empty()).then_some(trimmed)
        });
        let previous = origin.previous_turn();
        let record = TaskRecord {
            interactive_approval: config.interactive_approval,
            approvals: Vec::new(),
            session_id: previous
                .map(|task| task.session_id.clone())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| id.clone()),
            id,
            parent_task_id: previous.map(|task| task.id.clone()),
            handoff: origin.handoff().cloned(),
            permission: Some(config.permission),
            permission_context: Some(permission_context),
            execution_cwd: Some(execution_cwd.to_string_lossy().into_owned()),
            cli_id: input.cli_id,
            agent_id: input.agent_id,
            agent_name: input.agent_name,
            agent_fallback_reason: input.agent_fallback_reason,
            caller: request.caller.clone(),
            cwd: request.cwd.clone(),
            worktree_path,
            worktree_branch,
            prompt: request.prompt.clone(),
            files: request.files.clone(),
            model: config.model.clone(),
            reasoning_effort: request.reasoning_effort.clone(),
            resolved_model: None,
            resolved_reasoning_effort: None,
            state: TaskState::Queued,
            created_at: now.clone(),
            updated_at: now,
            started_at: None,
            finished_at: None,
            last_activity_at: None,
            queue_position: None,
            provider_session_id: previous.and_then(|task| task.provider_session_id.clone()),
            output: String::new(),
            validation: None,
            output_offset: None,
            output_total_bytes: None,
            output_next_offset: None,
            error: None,
            failure: None,
            exit_code: None,
            output_truncated: false,
            output_source_truncated: None,
            output_storage_shortfall: None,
            events: Vec::new(),
            dispatch_created: None,
            wait_command: None,
        };
        let source_context = match origin {
            Origin::Handoff(source, info) => handoff::source_context(&source, &info),
            _ => None,
        };
        let inserted = self
            .0
            .store
            .insert(record, request.idempotency_key.clone(), canonical_request)
            .await;
        let record = match inserted {
            Ok((record, true)) => record,
            result => {
                drop(guard);
                if let Some(tree) = prepared {
                    discard(tree).await.map_err(crate::internal)?;
                }
                let (record, _) = result?;
                let task = self.task(&record.id).await?;
                return Ok(self.dispatch_receipt(task, false));
            }
        };
        let (decisions, responses) = tokio::sync::mpsc::channel(4);
        let active = Arc::new(Active {
            decisions,
            validator,
            record: Mutex::new(record.clone()),
            cancel: CancellationToken::new(),
            changed: Notify::new(),
            persistence_failed: AtomicBool::new(false),
        });
        self.0
            .active
            .lock()
            .await
            .insert(record.id.clone(), active.clone());
        {
            let mut scheduler = self.0.scheduler.lock().await;
            scheduler.limit = settings.max_concurrent_tasks;
            scheduler.allow_concurrent_directory_writes =
                settings.allow_concurrent_directory_writes;
            scheduler.enqueue(ScheduledTask {
                id: record.id.clone(),
                cwd: execution_cwd.clone(),
                permission: config.permission,
            });
            service_log::record(
                ServiceLogLevel::Info,
                "service/task",
                "Task queued",
                Some(service_log::task_detail(&record)),
            );
            self.publish(&record, None);
        }
        request.timeout_secs = request
            .timeout_secs
            .or(settings.task_inactivity_timeout_secs);
        let warning_secs = settings.task_inactivity_warning_secs.filter(|warning| {
            request
                .timeout_secs
                .is_none_or(|timeout| *warning < timeout)
        });
        let (registered, ready) = oneshot::channel();
        let manager = self.clone();
        tokio::spawn(service_log::CURRENT.scope(self.0.log.clone(), async move {
            let result = manager
                .execute(
                    &active,
                    &config,
                    ExecutionRequest {
                        task: request,
                        instructions: input.instructions,
                        warning_secs,
                        responses,
                        source_context,
                    },
                    &execution_cwd,
                    &environment,
                    registered,
                )
                .await;
            manager.finish_execution(&active, result).await;
        }));
        let _ = ready.await;
        let task = self.task(&record.id).await?;
        Ok(self.dispatch_receipt(task, true))
    }

    async fn recheck_submission(
        &self,
        request: &StartTaskRequest,
        canonical_request: &str,
        settings: &Settings,
        origin: &Origin,
        worktree_revision: u64,
    ) -> Result<Option<TaskRecord>, ApiError> {
        if !self.accepting_tasks() {
            return Err(Self::stopping_error());
        }
        if let Some(task) = self
            .replay(request.idempotency_key.as_deref(), canonical_request)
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
            Origin::Handoff(source, _) => {
                self.handoff_source(&source.id).await?;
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
        if self.active_count().await >= 32 {
            return Err(ApiError::new(
                "queue_full",
                "The limit of 32 queued and running tasks has been reached",
            ));
        }
        Ok(None)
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
