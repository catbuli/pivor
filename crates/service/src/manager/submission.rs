mod admission;
mod policy;

pub(super) use policy::ResolvedTaskInput;

use super::{TaskManager, handoff, inputs, validation};
use crate::{executables::ExecutableEnvironment, service_log, worktree};
use admission::PreparedWorkspace;
use pivor_core::*;
use policy::WorktreePolicy;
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

fn validate_request(request: &mut StartTaskRequest, origin: &Origin) -> Result<(), ApiError> {
    if matches!(origin, Origin::New) {
        validate_target(request.cli_id, request.agent_id.as_ref())?;
        inputs::normalize_files(&mut request.files)?;
        inputs::validate_schema_size(request.output_schema.as_ref())?;
    }
    policy::validate_overrides(request)?;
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
    Ok(())
}

fn normalize_cwd(request: &mut StartTaskRequest, origin: &Origin) -> Result<PathBuf, ApiError> {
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
    Ok(cwd)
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
    worktree_policy: WorktreePolicy,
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
        validate_request(&mut request, &origin)?;
        let cwd = normalize_cwd(&mut request, &origin)?;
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
        let (settings, worktree_revision) = self.submission_snapshot().await?;
        policy::validate_workspace(&cwd, &settings)?;
        let input = ResolvedTaskInput::resolve(&mut request, &origin, &settings)?;
        policy::validate_override_capabilities(&request, input.cli_id)?;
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
        policy::validate_capabilities(&config, &request, &origin)?;
        let permission_context = policy::resolve_permissions(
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
        let worktree_policy = policy::worktree_policy(
            &origin,
            request.worktree,
            settings.default_worktree,
            config.permission,
        );
        let workspace = self
            .resolve_workspace(&cwd, &origin, worktree_policy)
            .await?;
        policy::apply_model_defaults(&mut config, &mut request, &origin)?;
        let environment = self.preflight_cli(&mut config, &request, &origin).await?;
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
            worktree_policy,
            worktree_revision,
        };
        self.submit_prepared(submission, cwd, workspace).await
    }

    async fn submission_snapshot(&self) -> Result<(Settings, u64), ApiError> {
        let _guard = self.0.starts.lock().await;
        Ok((
            self.settings().await?,
            self.0.worktree_revision.load(Ordering::Relaxed),
        ))
    }

    async fn resolve_workspace(
        &self,
        cwd: &Path,
        origin: &Origin,
        worktree_policy: WorktreePolicy,
    ) -> Result<PreparedWorkspace, ApiError> {
        let source = match worktree_policy {
            WorktreePolicy::Reuse => origin.workspace_source(),
            _ => None,
        };
        let worktree_path = source.and_then(|task| task.worktree_path.clone());
        let worktree_branch = source.and_then(|task| task.worktree_branch.clone());
        let (execution_cwd, original_root) = if let Some(path) = worktree_path.clone() {
            let original_cwd = cwd.to_path_buf();
            let data_dir = self.0.data_dir.clone();
            let shared_task = source.filter(|_| origin.handoff().is_some()).cloned();
            let (execution_cwd, original_root) = service_log::spawn_blocking(move || {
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
                    source
                        .map(|task| format!("{} | {}", service_log::task_detail(task), error.code)),
                );
            })?;
            (execution_cwd, Some(original_root))
        } else {
            (cwd.to_path_buf(), None)
        };
        Ok(PreparedWorkspace {
            execution_cwd,
            worktree_path,
            worktree_branch,
            original_root,
            created: None,
        })
    }

    async fn preflight_cli(
        &self,
        config: &mut CliConfig,
        request: &StartTaskRequest,
        origin: &Origin,
    ) -> Result<Arc<ExecutableEnvironment>, ApiError> {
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
        Ok(environment)
    }

    async fn submit_prepared(
        &self,
        submission: Submission,
        cwd: PathBuf,
        workspace: PreparedWorkspace,
    ) -> Result<TaskRecord, ApiError> {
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
                    let result = manager.commit_submission(submission, cwd, workspace).await;
                    let _ = receipt.send(result);
                }));
        }
        submitted.await.map_err(crate::internal)?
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

    fn request() -> StartTaskRequest {
        serde_json::from_value(json!({"cli_id":"codex","cwd":"/workspace","prompt":"run"})).unwrap()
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
        let agent = AgentId("agt_rules".into());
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
