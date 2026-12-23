use super::{
    Active, TaskManager,
    execution::ExecutionRequest,
    handoff::{
        PreparedHandoffContext,
        summary::{self, PreparedSummary, SummaryExecution},
    },
    orchestration::{PrerequisiteCallback, PrerequisiteHandle},
    submission::ResolvedTaskInput,
};
use crate::{executables::ExecutableEnvironment, scheduler::ScheduledTask, service_log};
use pivor_core::*;
use std::{
    path::PathBuf,
    sync::{Arc, Weak, atomic::AtomicBool},
};
use tokio::sync::{Mutex, Notify, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

pub(super) struct SubmissionPlan {
    pub target: PreparedTask,
    pub prerequisite: Option<PreparedTask>,
}

impl SubmissionPlan {
    fn with_summary(
        mut self,
        summary: Result<PreparedSummary, ContextSummaryReason>,
        settings: &Settings,
    ) -> Self {
        let Some(handoff) = &mut self.target.record.handoff else {
            return self;
        };
        let PreparedSummary {
            config,
            output_schema,
            validator,
            execution,
            original_bytes,
        } = match summary {
            Ok(summary) => summary,
            Err(reason) => {
                handoff.summary_status = Some(ContextSummaryStatus::Skipped);
                handoff.summary_reason = Some(reason);
                return self;
            }
        };
        let id = uuid::Uuid::new_v4().to_string();
        let origin = ContextSummaryOrigin {
            source_task_id: handoff.source_task_id.clone(),
            target_task_id: self.target.record.id.clone(),
        };
        handoff.summary_task_id = Some(id.clone());
        handoff.summary_status = Some(ContextSummaryStatus::Pending);
        let cwd = execution.cwd();
        let request = StartTaskRequest {
            cli_id: Some(config.id),
            cwd: cwd.to_string_lossy().into_owned(),
            prompt: summary::SUMMARY_PROMPT.to_owned(),
            worktree: Some(false),
            agent_id: None,
            files: None,
            output_schema,
            idempotency_key: None,
            timeout_secs: None,
            model: config.model.clone(),
            reasoning_effort: config.reasoning_effort.clone(),
            permission: Some(PermissionMode::ReadOnly),
            caller: None,
        };
        let mut prerequisite = PreparedTask::new(TaskPreparation {
            id,
            previous: None,
            handoff: None,
            worktree_path: None,
            worktree_branch: None,
            permission_context: PermissionContext {
                configured: PermissionMode::ReadOnly,
                requested: None,
                agent_permission: None,
                source: PermissionSource::Settings,
                settings_revision: settings.revision,
                native_mode: crate::adapters::native_mode(&config),
                previous_permission: None,
                codex_sandbox: crate::adapters::sandbox_summary(&config),
                auto_review: config.auto_review,
                antigravity_sandbox: crate::adapters::antigravity_sandbox_summary(&config),
                deepseek_sandbox: crate::adapters::deepseek::sandbox_summary(&config),
            },
            input: ResolvedTaskInput::context_summary(config.id),
            config,
            request,
            execution_cwd: cwd,
            environment: self.target.environment.clone(),
            validator: Some(validator),
            handoff_context: None,
            settings,
        });
        prerequisite.record.kind = TaskKind::ContextSummary;
        prerequisite.record.summary_origin = Some(origin);
        prerequisite.summary_execution = Some(execution);
        self.prerequisite = Some(prerequisite);
        self.target.on_prerequisite = Some(Box::new(move |record, request, completion| {
            summary::resolve_summary(record, request, completion, original_bytes);
        }));
        self
    }

    fn drop_prerequisite(&mut self, reason: ContextSummaryReason) {
        if self.prerequisite.take().is_none() {
            return;
        }
        self.target.on_prerequisite = None;
        if let Some(handoff) = &mut self.target.record.handoff
            && handoff.summary_status == Some(ContextSummaryStatus::Pending)
        {
            handoff.summary_task_id = None;
            handoff.summary_status = Some(ContextSummaryStatus::Skipped);
            handoff.summary_reason = Some(reason);
        }
    }
}

pub(super) struct TaskPreparation<'a> {
    pub id: String,
    pub previous: Option<&'a TaskRecord>,
    pub handoff: Option<TaskHandoff>,
    pub worktree_path: Option<String>,
    pub worktree_branch: Option<String>,
    pub permission_context: PermissionContext,
    pub input: ResolvedTaskInput,
    pub config: CliConfig,
    pub request: StartTaskRequest,
    pub execution_cwd: PathBuf,
    pub environment: Arc<ExecutableEnvironment>,
    pub validator: Option<jsonschema::Validator>,
    pub handoff_context: Option<PreparedHandoffContext>,
    pub settings: &'a Settings,
}

pub(super) struct PreparedTask {
    record: TaskRecord,
    config: CliConfig,
    request: StartTaskRequest,
    execution_cwd: PathBuf,
    environment: Arc<ExecutableEnvironment>,
    validator: Option<jsonschema::Validator>,
    instructions: Option<String>,
    warning_secs: Option<u32>,
    handoff_context: Option<PreparedHandoffContext>,
    on_prerequisite: Option<PrerequisiteCallback>,
    summary_execution: Option<SummaryExecution>,
}

pub(super) struct RegisteredTask {
    pub active: Arc<Active>,
    pub config: CliConfig,
    pub execution_cwd: PathBuf,
    pub environment: Arc<ExecutableEnvironment>,
    pub execution: ExecutionRequest,
}

impl PreparedTask {
    pub(super) fn new(preparation: TaskPreparation<'_>) -> Self {
        let TaskPreparation {
            id,
            previous,
            handoff,
            worktree_path,
            worktree_branch,
            permission_context,
            input,
            config,
            mut request,
            execution_cwd,
            environment,
            validator,
            handoff_context,
            settings,
        } = preparation;
        request.caller = request
            .caller
            .map(|value| {
                value
                    .trim()
                    .chars()
                    .filter(|character| !character.is_control())
                    .take(64)
                    .collect::<String>()
            })
            .filter(|value| !value.is_empty());
        request.timeout_secs = request
            .timeout_secs
            .or(settings.task_inactivity_timeout_secs);
        let warning_secs = settings.task_inactivity_warning_secs.filter(|warning| {
            request
                .timeout_secs
                .is_none_or(|timeout| *warning < timeout)
        });
        let now = crate::now();
        let record = TaskRecord {
            kind: TaskKind::Standard,
            summary_origin: None,
            interactive_approval: config.interactive_approval,
            approvals: Vec::new(),
            session_id: previous
                .map(|task| task.session_id.clone())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| id.clone()),
            id,
            parent_task_id: previous.map(|task| task.id.clone()),
            handoff,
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
            queue_wait_reason: None,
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
            answer_span: None,
            output_storage_shortfall: None,
            events: Vec::new(),
            dispatch_created: None,
            wait_command: None,
        };
        Self {
            record,
            config,
            request,
            execution_cwd,
            environment,
            validator,
            instructions: input.instructions,
            warning_secs,
            handoff_context,
            on_prerequisite: None,
            summary_execution: None,
        }
    }

    fn scheduled(&self) -> ScheduledTask {
        ScheduledTask {
            id: self.record.id.clone(),
            cwd: self.execution_cwd.clone(),
            permission: self.config.permission,
            blocked_by: None,
        }
    }

    fn register(
        self,
        cancel: CancellationToken,
        prerequisite: Option<Weak<Active>>,
    ) -> RegisteredTask {
        let (decisions, responses) = mpsc::channel(4);
        RegisteredTask {
            active: Arc::new(Active {
                decisions,
                validator: self.validator,
                record: Mutex::new(self.record),
                cancel,
                prerequisite,
                changed: Notify::new(),
                persistence_failed: AtomicBool::new(false),
            }),
            config: self.config,
            execution_cwd: self.execution_cwd,
            environment: self.environment,
            execution: ExecutionRequest {
                task: self.request,
                instructions: self.instructions,
                warning_secs: self.warning_secs,
                responses,
                handoff_context: self.handoff_context,
                handoff_summary: None,
                summary: self.summary_execution,
            },
        }
    }
}

impl TaskManager {
    pub(super) fn submission_plan(
        &self,
        target: PreparedTask,
        summary: Option<Result<PreparedSummary, ContextSummaryReason>>,
        settings: &Settings,
    ) -> SubmissionPlan {
        let plan = SubmissionPlan {
            target,
            prerequisite: None,
        };
        let plan = match summary {
            Some(summary) => plan.with_summary(summary, settings),
            None => plan,
        };
        #[cfg(feature = "test-fixtures")]
        let plan = if plan.prerequisite.is_none() {
            fixture::with_prerequisite(plan, self.0.fixture_prerequisite.as_deref())
        } else {
            plan
        };
        plan
    }

    async fn active_summary_count(&self) -> usize {
        let tasks = self
            .0
            .active
            .lock()
            .await
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let mut count = 0;
        for task in tasks {
            let record = task.record.lock().await;
            count +=
                usize::from(record.kind == TaskKind::ContextSummary && !record.state.is_terminal());
        }
        count
    }

    pub(super) async fn register_plan(
        &self,
        mut plan: SubmissionPlan,
        canonical_request: String,
        settings: &Settings,
    ) -> Result<(TaskRecord, bool), ApiError> {
        let active_count = self.active_count().await;
        let active_limit = settings.max_active_tasks;
        if active_count >= active_limit {
            return Err(ApiError::new(
                "queue_full",
                format!("The limit of {active_limit} active tasks has been reached"),
            ));
        }
        let has_summary = plan
            .prerequisite
            .as_ref()
            .is_some_and(|task| task.summary_execution.is_some());
        if active_count + 1 == active_limit
            || (has_summary && self.active_summary_count().await >= summary::MAX_ACTIVE_SUMMARIES)
        {
            plan.drop_prerequisite(ContextSummaryReason::CapacityUnavailable);
        }
        let mut prerequisite_record = plan.prerequisite.as_ref().map(|task| task.record.clone());
        let result = self
            .0
            .store
            .insert_plan(
                plan.target.record.clone(),
                prerequisite_record.clone(),
                plan.target.request.idempotency_key.clone(),
                canonical_request.clone(),
            )
            .await;
        let (mut record, created) = match result {
            Err(_) if has_summary && prerequisite_record.is_some() => {
                plan.drop_prerequisite(ContextSummaryReason::Unavailable);
                prerequisite_record = None;
                self.0
                    .store
                    .insert_plan(
                        plan.target.record.clone(),
                        None,
                        plan.target.request.idempotency_key.clone(),
                        canonical_request,
                    )
                    .await?
            }
            result => result?,
        };
        if !created {
            return Ok((record, false));
        }

        let scheduled_target = plan.target.scheduled();
        let scheduled_prerequisite = plan.prerequisite.as_ref().map(PreparedTask::scheduled);
        let cancel = CancellationToken::new();
        let prerequisite = plan
            .prerequisite
            .map(|task| task.register(cancel.child_token(), None));
        let callback = plan.target.on_prerequisite.take();
        let target = plan.target.register(
            cancel,
            prerequisite
                .as_ref()
                .map(|task| Arc::downgrade(&task.active)),
        );
        {
            let mut active = self.0.active.lock().await;
            active.insert(record.id.clone(), target.active.clone());
            if let Some((task, scheduled)) =
                prerequisite.as_ref().zip(scheduled_prerequisite.as_ref())
            {
                active.insert(scheduled.id.clone(), task.active.clone());
            }
        }
        {
            let mut scheduler = self.0.scheduler.lock().await;
            scheduler.limit = settings.max_concurrent_tasks;
            scheduler.allow_concurrent_directory_writes =
                settings.allow_concurrent_directory_writes;
            scheduler.enqueue_group(scheduled_target, scheduled_prerequisite);
        }
        self.fill_queue_status(&mut record).await;
        for queued in prerequisite_record
            .as_ref()
            .into_iter()
            .chain(std::iter::once(&record))
        {
            service_log::record(
                ServiceLogLevel::Info,
                "service/task",
                "Task queued",
                Some(service_log::task_detail(queued)),
            );
            self.publish(queued, None);
        }
        let handle = prerequisite.zip(prerequisite_record).map(|(task, record)| {
            let (sender, completion) = oneshot::channel();
            self.spawn_execution(task, None, Some(sender));
            PrerequisiteHandle::new(record.id, completion, callback)
        });
        self.spawn_execution(target, handle, None);
        Ok((record, true))
    }
}

#[cfg(feature = "test-fixtures")]
mod fixture;
