use super::{Active, TaskManager, inputs, validation};
use crate::{
    adapters::{
        self, ParsedOutput, PreparedCommand, ResolvedSettings, RolloutLookup,
        interaction::Interaction,
    },
    clis,
    executables::ExecutableEnvironment,
    process::ManagedChild,
    service_log,
};
use pivor_core::*;
use std::{path::Path, sync::atomic::Ordering, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    sync::oneshot,
    time::Instant,
};

const MAX_STDOUT_LINE_BYTES: usize = 2 * MAX_LOG_BYTES;
const MAX_EVENT_TEXT_BYTES: usize = 512;
const STREAM_UPDATE_INTERVAL: Duration = Duration::from_millis(100);
const DEEPSEEK_CANCEL_PROMPT_GRACE: Duration = Duration::from_secs(5);
const DEEPSEEK_CANCEL_CLOSE_GRACE: Duration = Duration::from_secs(1);
const DEEPSEEK_ACP_EOF: &str = "deepseek_acp_eof";
type OutputEvent = Result<(bool, String, bool), ApiError>;

#[cfg(test)]
#[derive(Default)]
pub(super) struct ExecutionGates {
    pub retry: Option<ExecutionGate<()>>,
    pub settlement: Option<ExecutionGate<bool>>,
    pub approval: Option<ExecutionGate<ApprovalExpiry>>,
}

#[cfg(test)]
pub(super) struct ApprovalExpiry {
    pub deadline: Instant,
    pub decisions_at_expiry: oneshot::Sender<usize>,
}

#[cfg(test)]
pub(super) struct ExecutionGate<T> {
    pub prompt: String,
    pub ready: oneshot::Sender<String>,
    pub release: oneshot::Receiver<T>,
}

#[cfg(test)]
async fn wait_for_execution_gate<T>(gate: Option<ExecutionGate<T>>, id: &str) -> Option<T> {
    let ExecutionGate { ready, release, .. } = gate?;
    ready.send(id.into()).ok()?;
    release.await.ok()
}

#[cfg(test)]
fn take_matching_gate<T>(
    gate: &mut Option<ExecutionGate<T>>,
    prompt: &str,
) -> Option<ExecutionGate<T>> {
    if gate.as_ref().is_some_and(|gate| gate.prompt == prompt) {
        gate.take()
    } else {
        None
    }
}

fn event_text_bytes(event: &TaskEvent) -> usize {
    event.text.len()
        + event
            .steps
            .iter()
            .map(|step| {
                step.title.len()
                    + step.id.as_ref().map_or(0, String::len)
                    + step.detail.as_ref().map_or(0, String::len)
            })
            .sum::<usize>()
}

async fn rollout_observation(
    receiver: &mut Option<tokio::sync::mpsc::Receiver<ResolvedSettings>>,
) -> Option<ResolvedSettings> {
    match receiver {
        Some(receiver) => receiver.recv().await,
        None => std::future::pending().await,
    }
}

fn sync_resolved_settings(
    record: &mut TaskRecord,
    parsed: &ParsedOutput,
    rollout: &ResolvedSettings,
) -> bool {
    let model = parsed.resolved_model.as_ref().or(rollout.model.as_ref());
    let effort = parsed
        .resolved_reasoning_effort
        .as_ref()
        .or(rollout.reasoning_effort.as_ref());
    if record.resolved_model.as_ref() == model
        && record.resolved_reasoning_effort.as_ref() == effort
    {
        return false;
    }
    record.resolved_model = model.cloned();
    record.resolved_reasoning_effort = effort.cloned();
    true
}

struct OutputReaders([tokio::task::JoinHandle<()>; 2]);

pub(super) struct ExecutionRequest {
    pub task: StartTaskRequest,
    pub instructions: Option<String>,
    pub warning_secs: Option<u32>,
    pub responses: tokio::sync::mpsc::Receiver<super::approvals::Decision>,
    pub handoff_context: Option<super::handoff::PreparedHandoffContext>,
    pub handoff_summary: Option<serde_json::Value>,
    pub summary: Option<super::handoff::summary::SummaryExecution>,
}

pub(super) struct ExecutionSettlement {
    cleanup_confirmed: bool,
    persisted: bool,
}

pub(super) struct ExecutionCompletion {
    pub task: TaskRecord,
    pub cleanup_confirmed: bool,
    pub persisted: bool,
}

async fn inactivity_elapsed(since: Instant, seconds: Option<u32>) -> u32 {
    let Some(seconds) = seconds else {
        return std::future::pending().await;
    };
    tokio::time::sleep_until(since + Duration::from_secs(seconds.into())).await;
    seconds
}

async fn deadline_elapsed(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

impl Drop for OutputReaders {
    fn drop(&mut self) {
        for reader in &self.0 {
            reader.abort();
        }
    }
}

impl TaskManager {
    async fn warn_inactive(&self, active: &Active, inactive_secs: u32) {
        let record = active.record.lock().await;
        if record.state != TaskState::Running || active.cancel.is_cancelled() {
            return;
        }
        service_log::record(
            ServiceLogLevel::Warn,
            "service/task",
            "Task is still running without output",
            Some(format!(
                "{} | inactive_secs={inactive_secs}",
                service_log::task_detail(&record)
            )),
        );
        self.publish_update(
            &record,
            None,
            Some(TaskStreamNotice::Inactivity {
                cli_id: record.cli_id,
                inactive_secs,
            }),
        );
    }

    pub(super) async fn transition(
        &self,
        active: &Active,
        record: &mut TaskRecord,
        state: TaskState,
    ) -> Result<(), ApiError> {
        record.state = if active.cancel.is_cancelled() {
            TaskState::Cancelling
        } else {
            state
        };
        record.updated_at = crate::now();
        if record.state == TaskState::Starting {
            record.started_at = Some(record.updated_at.clone());
        }
        self.0.store.save_task(record.clone()).await?;
        if record.state == TaskState::Running {
            service_log::record(
                ServiceLogLevel::Info,
                "service/task",
                "Task started",
                Some(service_log::task_detail(record)),
            );
        }
        self.publish(record, None);
        active.changed.notify_waiters();
        Ok(())
    }

    pub(super) async fn cancel_before_execution(&self, active: &Active) -> ExecutionSettlement {
        let mut record = active.record.lock().await;
        record.state = TaskState::Cancelled;
        self.persist_finished_task(active, &mut record, true, None)
            .await
    }

    pub(super) async fn finish_execution(
        &self,
        active: &Active,
        result: Result<ExecutionSettlement, ApiError>,
        completion: Option<oneshot::Sender<ExecutionCompletion>>,
    ) {
        let mut task = active.record.lock().await;
        let settlement = match result {
            Ok(settlement) => settlement,
            Err(_) if active.cancel.is_cancelled() => {
                task.state = TaskState::Cancelled;
                self.persist_finished_task(active, &mut task, true, None)
                    .await
            }
            Err(error) => {
                task.state = TaskState::Failed;
                if let Some(category) = match error.code.as_str() {
                    "zcode_login_required" => Some(TaskFailureCategory::Authentication),
                    "execution_deadline" => Some(TaskFailureCategory::Timeout),
                    _ => None,
                } {
                    task.failure = Some(crate::task_failure::from_message(
                        &error.message,
                        TaskFailureSource::Service,
                        category,
                    ));
                }
                task.error = Some(error.message);
                self.persist_finished_task(active, &mut task, true, Some(&error.code))
                    .await
            }
        };
        let id = task.id.clone();
        let completion = completion.map(|sender| {
            (
                sender,
                ExecutionCompletion {
                    task: task.clone(),
                    cleanup_confirmed: settlement.cleanup_confirmed,
                    persisted: settlement.persisted,
                },
            )
        });
        {
            let mut scheduler = self.0.scheduler.lock().await;
            Self::protect_unconfirmed_task_directory(&mut scheduler, &task);
            scheduler.release(&id);
        }
        drop(task);
        if settlement.persisted {
            self.0.active.lock().await.remove(&id);
        } else {
            active.persistence_failed.store(true, Ordering::Relaxed);
        }
        if let Some((sender, result)) = completion {
            let _ = sender.send(result);
        }
        self.0.schedule_changed.notify_waiters();
        active.changed.notify_waiters();
    }

    async fn persist_finished_task(
        &self,
        active: &Active,
        task: &mut TaskRecord,
        cleanup_confirmed: bool,
        code: Option<&str>,
    ) -> ExecutionSettlement {
        task.updated_at = crate::now();
        task.finished_at = Some(task.updated_at.clone());
        task.queue_position = None;
        task.queue_wait_reason = None;
        task.clear_approval_details();
        super::orchestration::settle_pending_summary(task);
        if active.validator.is_some() {
            task.validation.get_or_insert(OutputValidation::Missing);
        }
        if task.failure.is_none()
            && let Some(message) = task.error.as_deref()
        {
            task.failure = Some(crate::task_failure::from_message(
                message,
                TaskFailureSource::Service,
                TaskFailureCategory::Unknown,
            ));
        }
        let level = match task.state {
            TaskState::Failed | TaskState::Interrupted => ServiceLogLevel::Warn,
            _ => ServiceLogLevel::Info,
        };
        let mut detail = service_log::task_detail(task);
        if let Some(exit_code) = task.exit_code {
            detail.push_str(&format!(" | exit_code={exit_code}"));
        }
        if let Some(code) = code {
            detail.push_str(&format!(" | code={code}"));
        }
        service_log::record(
            level,
            "service/task",
            if code == Some("timeout") {
                "Task timed out"
            } else {
                "Task finished"
            },
            Some(detail),
        );
        let mut result = self.save_finished_task(task, cleanup_confirmed).await;
        if result.is_err() {
            #[cfg(test)]
            {
                let gate = take_matching_gate(
                    &mut self.0.execution_gates.lock().await.retry,
                    &task.prompt,
                );
                wait_for_execution_gate(gate, &task.id).await;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
            result = self.save_finished_task(task, cleanup_confirmed).await;
        }
        if let Err(error) = &result {
            service_log::record(
                ServiceLogLevel::Error,
                "service/storage",
                "Could not save the final task state. The service retained it in memory",
                Some(format!(
                    "{} | {}",
                    service_log::task_detail(task),
                    error.code
                )),
            );
        }
        crate::ipc::mark_done(&self.0.data_dir, task);
        self.publish(task, None);
        ExecutionSettlement {
            cleanup_confirmed,
            persisted: result.is_ok(),
        }
    }

    async fn save_finished_task(
        &self,
        task: &TaskRecord,
        cleanup_confirmed: bool,
    ) -> Result<(), ApiError> {
        if cleanup_confirmed {
            match self.0.store.save_task_and_clear_process(task.clone()).await {
                Ok(()) => return Ok(()),
                Err(error) => service_log::record(
                    ServiceLogLevel::Error,
                    "service/storage",
                    "Could not save the final task state and clear the process record",
                    Some(format!(
                        "{} | {}",
                        service_log::task_detail(task),
                        error.code
                    )),
                ),
            }
        }
        self.0.store.save_task(task.clone()).await
    }

    pub(super) async fn execute(
        &self,
        active: &Active,
        config: &CliConfig,
        execution: ExecutionRequest,
        execution_cwd: &Path,
        environment: &ExecutableEnvironment,
    ) -> Result<ExecutionSettlement, ApiError> {
        let (id, session_id, worktree_path, handoff) = {
            let record = active.record.lock().await;
            (
                record.id.clone(),
                record.provider_session_id.clone(),
                record.worktree_path.clone(),
                record.handoff.as_ref().map(|_| record.clone()),
            )
        };
        let ExecutionRequest {
            task: mut request,
            instructions,
            warning_secs,
            mut responses,
            handoff_context,
            handoff_summary,
            mut summary,
        } = execution;
        let is_summary = summary.is_some();
        let deadline = summary
            .as_ref()
            .map(|summary| Instant::now() + summary.timeout);
        if let Some(summary) = &mut summary {
            request.prompt = std::mem::take(&mut summary.input);
        }
        let live_changes = if let Some(record) = handoff {
            let data_dir = self.0.data_dir.clone();
            let cwd = execution_cwd.to_owned();
            service_log::spawn_blocking(move || {
                super::handoff::prepare_execution(&data_dir, &record, &cwd)
            })
            .await
            .map_err(crate::internal)??
        } else {
            None
        };
        if request.files.is_some()
            && inputs::resolve_files(
                request.files.as_deref(),
                execution_cwd,
                worktree_path.as_deref().map_or(execution_cwd, Path::new),
                None,
            )? != request.files
        {
            return Err(ApiError::new(
                "invalid_request",
                "A path in files changed while the task was queued",
            ));
        }
        let reference = super::handoff::render(
            handoff_summary
                .map(super::handoff::PreparedHandoffContext::Summarized)
                .or(handoff_context),
            live_changes,
            inputs::handoff_budget(&request, instructions.as_deref())?,
        )?;
        inputs::attach_references(&mut request, instructions.as_deref(), reference.as_deref())?;
        let PreparedCommand {
            mut command,
            temporary_file,
            resolved_settings,
        } = tokio::select! {
            biased;
            _ = active.cancel.cancelled() => return Ok(self.cancel_before_execution(active).await),
            _ = deadline_elapsed(deadline) => return Err(ApiError::new("execution_deadline", "Context summary timed out")),
            result = clis::prepare_cli_command(
                config,
                &request,
                execution_cwd,
                session_id.as_deref(),
                environment,
                &self.0.data_dir,
            ) => result?,
        };
        let (interaction, resolved_settings) = if config.interactive_approval {
            let (desired, resolved) = if config.id == CliId::Deepseek {
                (resolved_settings, ResolvedSettings::default())
            } else {
                (ResolvedSettings::default(), resolved_settings)
            };
            (
                Some(Interaction::start(
                    config,
                    &request,
                    execution_cwd,
                    session_id.as_deref(),
                    desired,
                )?),
                resolved,
            )
        } else {
            (None, resolved_settings)
        };
        let rollout_lookup = (!is_summary)
            .then(|| RolloutLookup::for_execution(config, environment, execution_cwd))
            .flatten();
        command.env("PIVOR_PARENT_TASK_ID", &id);
        let mut process = {
            let record = active.record.lock().await;
            if record.state == TaskState::Cancelling || active.cancel.is_cancelled() {
                drop(record);
                return Ok(self.cancel_before_execution(active).await);
            }
            if config.interactive_approval {
                ManagedChild::spawn_with_stdin(command, std::process::Stdio::piped())
            } else {
                ManagedChild::spawn(command)
            }
        }
        .map_err(|error| {
            service_log::record(
                ServiceLogLevel::Error,
                "service/process",
                "Could not start the managed CLI",
                Some(format!(
                    "task_id={id} | cli_id={:?} | code=spawn_failed | {}",
                    config.id,
                    service_log::io_detail(&error)
                )),
            );
            ApiError::new(
                "spawn_failed",
                format!("Could not start CLI ({}): {error}", config.executable),
            )
        })?;
        let deepseek_acp = config.id == CliId::Deepseek && config.interactive_approval;
        let mut timeout_cleanup = None;
        let mut channel = None;
        let result = async {
            if let Some(identity) = process.identity() {
                self.0.store.save_task_process(id.clone(), identity).await?;
            }
            let (sender, mut receiver) = tokio::sync::mpsc::channel::<OutputEvent>(4);
            let stdout = process
                .child
                .stdout
                .take()
                .ok_or_else(|| ApiError::new("spawn_failed", "Could not read CLI output"))?;
            let stderr = process
                .child
                .stderr
                .take()
                .ok_or_else(|| ApiError::new("spawn_failed", "Could not read CLI error output"))?;
            let stdout_sender = sender.clone();
            let _readers = OutputReaders([
                tokio::spawn(async move {
                    if read_lines(stdout, stdout_sender.clone(), false).await && deepseek_acp {
                        let _ = stdout_sender.send(Err(ApiError::new(
                            DEEPSEEK_ACP_EOF,
                            "Harness ACP output closed before the session finished",
                        ))).await;
                    }
                }),
                tokio::spawn(async move {
                    read_lines(stderr, sender, true).await;
                }),
            ]);
            let mut parsed = ParsedOutput {
                resolved_model: resolved_settings.model,
                resolved_reasoning_effort: resolved_settings.reasoning_effort,
                output_schema: request.output_schema.is_some(),
                ..Default::default()
            };
            let mut rollout_settings = ResolvedSettings::default();
            {
                let mut record = active.record.lock().await;
                sync_resolved_settings(&mut record, &parsed, &rollout_settings);
                self.transition(active, &mut record, TaskState::Running).await?;
            }
            let mut log = if is_summary {
                None
            } else {
                Some(tokio::fs::File::create(self.log_path(&id))
                    .await.map_err(crate::internal)?)
            };
            let mut log_bytes = 0usize;
            let mut rollout_updates = None;
            let mut rollout_started = false;
            channel = if let Some(interaction) = interaction {
                Some(super::approvals::Channel::open(
                    self, active, process.child.stdin.take(), interaction,
                ).await?)
            } else {
                None
            };
            let mut stderr_summary = String::new();
            let mut sequence = 0u32;
            let mut output_bytes = 0usize;
            let mut last_save = Instant::now();
            let mut stream_update_at = None;
            let mut last_output = Instant::now();
            let mut warning_since = last_output;
            let mut pending_warning = warning_secs;
            let mut ended = None;
            let mut output_open = true;
            let mut stop_reason = None;
            #[cfg(test)]
            let mut decisions_at_expiry = None;
            loop {
                if ended.is_some() && !output_open {
                    break;
                }
                let expires = channel.as_ref().and_then(|c| c.deadline());
                #[cfg(test)]
                let expires = if let Some(channel) = channel.as_mut().filter(|channel| channel.waiting_for_input()) {
                    let gate = take_matching_gate(&mut self.0.execution_gates.lock().await.approval, &request.prompt);
                    if let Some(expiry) = wait_for_execution_gate(gate, &id).await {
                        channel.set_pending_deadlines(expiry.deadline);
                        decisions_at_expiry = Some(expiry.decisions_at_expiry);
                    }
                    channel.deadline()
                } else {
                    expires
                };
                let waiting = channel.as_ref().is_some_and(|c| c.waiting_for_input());
                tokio::select! {
                    biased;
                    _ = active.cancel.cancelled() => { stop_reason = Some("cancelled"); break; }
                    _ = deadline_elapsed(deadline) => { stop_reason = Some("timeout"); break; }
                    status = process.wait_for_exit_and_terminate(), if ended.is_none() => {
                        ended = Some(status.map_err(crate::internal)?);
                    }
                    _ = inactivity_elapsed(last_output, request.timeout_secs), if ended.is_none() => {
                        stop_reason = Some("timeout");
                        break;
                    }
                    _ = tokio::time::sleep_until(expires.unwrap_or_else(Instant::now)), if expires.is_some() => {
                        #[cfg(test)]
                        if let Some(observed) = decisions_at_expiry.take() {
                            let _ = observed.send(responses.len());
                        }
                        stop_reason = Some(if active.record.lock().await.state == TaskState::WaitingInput {
                            "approval_timeout"
                        } else {
                            "protocol_timeout"
                        });
                        break
                    }
                    Some(decision) = responses.recv(), if channel.is_some() && ended.is_none() => {
                        if let Some(channel) = channel.as_mut() {
                            channel.decide(decision).await?;
                            if waiting && !channel.waiting_for_input() {
                                warning_since = Instant::now();
                            }
                        }
                    }
                    _ = tokio::time::sleep_until(stream_update_at.unwrap_or_else(Instant::now)), if stream_update_at.is_some() => {
                        stream_update_at = None;
                        self.publish(&*active.record.lock().await, None);
                        active.changed.notify_waiters();
                    }
                    event = receiver.recv(), if output_open => {
                        let Some(event) = event else {
                            output_open = false;
                            continue;
                        };
                        let (stderr, mut line, truncated) = match event {
                            Ok(event) => event,
                            Err(error) if error.code == DEEPSEEK_ACP_EOF => {
                                if parsed.completed {
                                    continue;
                                }
                                return Err(error);
                            }
                            Err(error) => {
                                parsed.failure_detail = Some(crate::task_failure::from_message(
                                    &error.message,
                                    TaskFailureSource::Service,
                                    TaskFailureCategory::Protocol,
                                ));
                                parsed.failure = Some(error.message);
                                stop_reason = Some("output_error");
                                break;
                            }
                        };
                        last_output = Instant::now();
                        warning_since = last_output;
                        pending_warning = warning_secs;
                        if let Some(channel) = channel.as_mut() {
                            if stderr || !channel.receive(&line, &mut parsed).await? {
                                continue;
                            }
                            line.clear();
                        } else if let Some(log) = log.as_mut().filter(|_| log_bytes < MAX_LOG_BYTES) {
                            let entry = serde_json::to_vec(&serde_json::json!({"stream": if stderr {"stderr"} else {"stdout"}, "text":line, "truncated":truncated})).map_err(crate::internal)?;
                            let remaining = MAX_LOG_BYTES - log_bytes;
                            if entry.len() < remaining { log.write_all(&entry).await.map_err(crate::internal)?; log.write_all(b"\n").await.map_err(crate::internal)?; log_bytes += entry.len() + 1; }
                            else { log_bytes = MAX_LOG_BYTES; }
                        }
                        if stderr && stderr_summary.len() < 2048 {
                            let mut text = line.clone();
                            cap(&mut text, 512);
                            stderr_summary.push_str(&text);
                            stderr_summary.push('\n');
                        }
                        let kind = if channel.is_some() {"interactive".into()} else if stderr { "stderr".into() } else { parsed.ingest(config.id, &line) };
                        if !rollout_started && (parsed.resolved_model.is_none() || parsed.resolved_reasoning_effort.is_none())
                            && let (Some(lookup), Some(thread)) = (
                                &rollout_lookup,
                                parsed.session_id.as_deref().or(session_id.as_deref()),
                            )
                        {
                            rollout_started = true;
                            rollout_updates = lookup.watch(thread);
                        }
                        let mut record = active.record.lock().await;
                        let settings_changed = sync_resolved_settings(&mut record, &parsed, &rollout_settings);
                        if !is_summary {
                            record.provider_session_id = session_id.clone().or_else(|| parsed.session_id.clone());
                            let bounded_len = parsed.answer.floor_char_boundary(MAX_OUTPUT_BYTES);
                            record.output = parsed.answer[..bounded_len].to_owned();
                            record.output_truncated |= truncated || parsed.truncated || parsed.answer.len() > bounded_len;
                        }
                        let occurred_at = crate::now();
                        let steps = if stderr { Vec::new() } else { std::mem::take(&mut parsed.steps) };
                        let event_sequence = if !is_summary && adapters::retains_event(config.id, &kind, &steps) {
                            sequence = sequence.saturating_add(1);
                            let mut text = line;
                            cap(&mut text, MAX_EVENT_TEXT_BYTES);
                            let event = TaskEvent { sequence, kind, text, occurred_at: Some(occurred_at.clone()), steps };
                            output_bytes += event_text_bytes(&event);
                            record.events.push(event);
                            while record.events.len() > MAX_EVENTS || output_bytes > MAX_OUTPUT_BYTES {
                                let removed = record.events.remove(0);
                                output_bytes -= event_text_bytes(&removed);
                                record.output_truncated = true;
                            }
                            Some(sequence)
                        } else {
                            None
                        };
                        record.updated_at = occurred_at.clone();
                        record.last_activity_at = Some(occurred_at);
                        if settings_changed || last_save.elapsed() > Duration::from_millis(500) {
                            self.0.store.save_task(record.clone()).await?;
                            last_save = Instant::now();
                        }
                        if event_sequence.is_some() || settings_changed {
                            stream_update_at = None;
                            self.publish(&record, event_sequence);
                            active.changed.notify_waiters();
                        } else {
                            stream_update_at.get_or_insert_with(|| Instant::now() + STREAM_UPDATE_INTERVAL);
                        }
                    }
                    settings = rollout_observation(&mut rollout_updates) => {
                        if let Some(settings) = settings {
                            rollout_settings = settings;
                            let mut record = active.record.lock().await;
                            if sync_resolved_settings(&mut record, &parsed, &rollout_settings) {
                                record.updated_at = crate::now();
                                self.0.store.save_task(record.clone()).await?;
                                last_save = Instant::now();
                                self.publish(&record, None);
                                active.changed.notify_waiters();
                            }
                        } else {
                            rollout_updates = None;
                        }
                    }
                    seconds = inactivity_elapsed(warning_since, pending_warning), if ended.is_none() && !waiting => {
                        pending_warning = None;
                        self.warn_inactive(active, seconds).await;
                    }
                }
            }
            if stop_reason.is_some() && let Some(channel) = channel.as_mut() {
                if channel.cancel().await {
                    let mut awaiting_prompt = channel.awaiting_prompt_response();
                    let mut deadline = Instant::now() + if awaiting_prompt {
                        DEEPSEEK_CANCEL_PROMPT_GRACE
                    } else {
                        DEEPSEEK_CANCEL_CLOSE_GRACE
                    };
                    while ended.is_none() || (output_open && !parsed.completed) {
                        tokio::select! {
                            _ = tokio::time::sleep_until(deadline) => {
                                if !awaiting_prompt {
                                    break;
                                }
                                awaiting_prompt = false;
                                deadline = Instant::now() + DEEPSEEK_CANCEL_CLOSE_GRACE;
                                channel.close_cancelled_prompt().await;
                            }
                            event = receiver.recv(), if output_open && !parsed.completed => match event {
                                Some(Ok((false, line, _))) => {
                                    match tokio::time::timeout_at(
                                        deadline, channel.receive(&line, &mut parsed)
                                    ).await {
                                        Ok(result) => { result?; }
                                        Err(_) => output_open = false,
                                    }
                                    if awaiting_prompt && !channel.awaiting_prompt_response() {
                                        awaiting_prompt = false;
                                        deadline = Instant::now() + DEEPSEEK_CANCEL_CLOSE_GRACE;
                                    }
                                }
                                Some(Ok(_)) => {}
                                Some(Err(error)) => return Err(error),
                                None => output_open = false,
                            },
                            status = process.wait_for_exit_and_terminate(), if ended.is_none() => {
                                ended = Some(status.map_err(crate::internal)?);
                            }
                        }
                    }
                } else if ended.is_none() {
                    let _ = tokio::time::timeout(Duration::from_millis(500), process.wait_for_exit()).await;
                }
            }
            responses.close();
            if stop_reason == Some("timeout") {
                let cleanup = process.terminate_process_tree_gracefully();
                tokio::pin!(cleanup);
                timeout_cleanup = Some(loop {
                    tokio::select! {
                        biased;
                        result = &mut cleanup => break result,
                        Some(_) = receiver.recv() => {}
                    }
                });
            }
            if let Some(log) = &mut log {
                log.flush().await.map_err(crate::internal)?;
            }
            Ok::<_, ApiError>((ended, stop_reason, parsed, stderr_summary, rollout_settings))
        }
        .await;
        let deepseek_unconfirmed = channel
            .as_ref()
            .is_some_and(super::approvals::Channel::has_unresolved_approved_tool);
        drop(channel);
        let cleanup = match timeout_cleanup {
            Some(result) => result,
            None => process.terminate_process_tree().await,
        };
        #[cfg(test)]
        let cleanup = {
            let gate = take_matching_gate(
                &mut self.0.execution_gates.lock().await.settlement,
                &request.prompt,
            );
            if wait_for_execution_gate(gate, &id).await == Some(false) {
                Err(std::io::Error::other("fixture cleanup unconfirmed"))
            } else {
                cleanup
            }
        };
        if cleanup.is_err() && deepseek_acp {
            if let Some(patch) = temporary_file {
                let _ = patch.keep();
            }
        } else {
            drop(temporary_file);
        }
        drop(summary);
        let mut result = result;
        if let Ok((_, _, parsed, _, rollout)) = &mut result
            && (parsed.resolved_model.is_none() || parsed.resolved_reasoning_effort.is_none())
            && let (Some(lookup), Some(thread)) = (
                &rollout_lookup,
                parsed.session_id.as_deref().or(session_id.as_deref()),
            )
            && let Some(settings) = lookup.read(thread).await
        {
            *rollout = settings;
        }
        let mut record = active.record.lock().await;
        if let Err(error) = &cleanup {
            service_log::record(
                ServiceLogLevel::Error,
                "service/process",
                "Could not confirm that the managed process exited",
                Some(format!(
                    "{} | {}",
                    service_log::task_detail(&record),
                    service_log::io_detail(error)
                )),
            );
        }
        let result = async {
            let (ended, stop_reason, mut parsed, stderr_summary, rollout_settings) = result?;
            let stop_reason = if active.cancel.is_cancelled()
                || (stop_reason.is_none()
                    && parsed.completed
                    && parsed.cancelled
                    && parsed.failure.is_none()
                    && ended.is_some_and(|status| status.success()))
            {
                Some("cancelled")
            } else {
                stop_reason
            };
            sync_resolved_settings(&mut record, &parsed, &rollout_settings);
            record.validation = active
                .validator
                .as_ref()
                .map(|validator| validation::check(validator, &parsed, stop_reason));
            if is_summary {
                let output = record
                    .validation
                    .as_mut()
                    .map(|validation| validation::summary_output(&parsed, validation))
                    .unwrap_or_default();
                record.output_source_truncated =
                    Some(record.validation == Some(OutputValidation::Truncated));
                record.output_truncated = record.output_source_truncated == Some(true);
                if parsed.failure.is_none() && ended.as_ref().is_some_and(|status| status.success())
                {
                    record.output = output;
                }
            } else {
                self.save_task_output(&mut record, std::mem::take(&mut parsed.answer))
                    .await?;
                record.answer_span = parsed.answer_span;
                record.output_source_truncated = Some(parsed.truncated);
            }
            Ok::<_, ApiError>((ended, stop_reason, parsed, stderr_summary))
        }
        .await;
        let (ended, stop_reason, parsed, stderr_summary) = match result {
            Ok(result) => result,
            Err(error) => {
                if !deepseek_acp && active.cancel.is_cancelled() && cleanup.is_ok() {
                    record.state = TaskState::Cancelled;
                } else {
                    record.state = TaskState::Failed;
                    record.error = Some(task_cleanup_error(Some(error.message), &cleanup));
                }
                if deepseek_unconfirmed {
                    adapters::deepseek::record_unconfirmed_stop(&mut record);
                }
                let mut persisted = self
                    .persist_finished_task(active, &mut record, cleanup.is_ok(), Some(&error.code))
                    .await;
                persisted.cleanup_confirmed &= !deepseek_unconfirmed;
                active.changed.notify_waiters();
                return Ok(persisted);
            }
        };
        if cleanup.is_ok()
            && let Some(reason) = stop_reason
        {
            service_log::record(
                ServiceLogLevel::Info,
                "service/process",
                "Managed process reaped",
                Some(format!("{} | {reason}", service_log::task_detail(&record))),
            );
        }
        record.exit_code = ended.and_then(|status| status.code());
        if !is_summary {
            record.provider_session_id = session_id.clone().or_else(|| parsed.session_id.clone());
        }
        let unconfirmed = crate::adapters::unconfirmed_execution(config.id)
            .filter(|_| stop_reason.is_some() || !parsed.completed || parsed.execution_unconfirmed);
        record.failure = match stop_reason {
            Some(reason @ ("timeout" | "approval_timeout" | "protocol_timeout")) => {
                Some(crate::task_failure::from_message(
                    timeout_message(reason),
                    TaskFailureSource::Service,
                    TaskFailureCategory::Timeout,
                ))
            }
            Some("cancelled") if !deepseek_acp || parsed.failure.is_none() => None,
            _ => parsed.failure_detail,
        };
        let failure_category = if unconfirmed.is_some() {
            TaskFailureCategory::Interrupted
        } else if record.exit_code != Some(0) {
            TaskFailureCategory::Process
        } else {
            TaskFailureCategory::Protocol
        };
        record.error = match stop_reason {
            Some(reason @ ("timeout" | "approval_timeout" | "protocol_timeout")) => Some(timeout_message(reason).into()),
            Some("cancelled") => None,
            Some("output_error") => parsed.failure,
            _ if parsed.failure.is_some() => parsed.failure.map(|failure| {
                if record.exit_code == Some(0) {
                    failure
                } else {
                    format!(
                        "{failure}. {}",
                        crate::executables::cli_exit_error(
                            Path::new(&config.executable),
                            ended,
                            &stderr_summary,
                        )
                    )
                }
            }),
            _ if record.exit_code != Some(0) => Some(crate::executables::cli_exit_error(
                Path::new(&config.executable),
                ended,
                &stderr_summary,
            )),
            _ if !parsed.completed => {
                Some("The CLI returned no supported completion event. Check the CLI version and output protocol".into())
            }
            _ if session_id
                .as_ref()
                .zip(parsed.session_id.as_ref())
                .is_some_and(|(expected, actual)| expected != actual) =>
            {
                Some("The CLI returned a different session ID from the one requested. This turn did not resume successfully".into())
            }
            _ => None,
        };
        if let Some(policy) = unconfirmed {
            record.error = Some(match record.error.take() {
                Some(error) => format!("{error}. {}", policy.disconnect_message),
                None => policy.disconnect_message.into(),
            });
        }
        if cleanup.is_err() {
            record.error = Some(task_cleanup_error(record.error.take(), &cleanup));
        }
        if record.failure.is_none()
            && let Some(message) = record.error.as_deref()
        {
            record.failure = Some(crate::task_failure::from_message(
                message,
                if cleanup.is_err() {
                    TaskFailureSource::Service
                } else {
                    TaskFailureSource::Cli
                },
                failure_category,
            ));
        }
        if is_summary && let Some(failure) = &mut record.failure {
            let message = "The context summary execution did not complete successfully";
            failure.message = message.into();
            failure.code = None;
            record.error = Some(message.into());
        }
        record.state = if unconfirmed.is_some() {
            TaskState::Interrupted
        } else if cleanup.is_err() || record.error.is_some() {
            TaskState::Failed
        } else if stop_reason == Some("cancelled") {
            TaskState::Cancelled
        } else {
            TaskState::Succeeded
        };
        if deepseek_unconfirmed {
            adapters::deepseek::record_unconfirmed_stop(&mut record);
        }
        let mut settlement = self
            .persist_finished_task(active, &mut record, cleanup.is_ok(), stop_reason)
            .await;
        settlement.cleanup_confirmed &= unconfirmed.is_none() && !deepseek_unconfirmed;
        active.changed.notify_waiters();
        Ok(settlement)
    }
}

fn timeout_message(reason: &str) -> &'static str {
    match reason {
        "approval_timeout" => "Approval timed out",
        "protocol_timeout" => "Interactive CLI handshake or shutdown timed out",
        _ => "Task timed out",
    }
}

fn task_cleanup_error(
    error: Option<String>,
    cleanup: &std::io::Result<std::process::ExitStatus>,
) -> String {
    match (error, cleanup) {
        (Some(error), Err(cleanup)) => {
            format!("{error}. Could not confirm that the CLI process group exited ({cleanup})")
        }
        (_, Err(cleanup)) => {
            format!("Could not confirm that the CLI process group exited ({cleanup})")
        }
        (Some(error), Ok(_)) => error,
        (None, Ok(_)) => String::new(),
    }
}

fn cap(text: &mut String, limit: usize) {
    text.truncate(text.floor_char_boundary(limit));
}

pub(in crate::manager) async fn read_lines(
    mut input: impl AsyncRead + Unpin,
    sender: tokio::sync::mpsc::Sender<OutputEvent>,
    stderr: bool,
) -> bool {
    let line_limit = if stderr {
        MAX_OUTPUT_BYTES
    } else {
        MAX_STDOUT_LINE_BYTES
    };
    let mut chunk = [0u8; 8192];
    let mut line = Vec::new();
    let mut truncated = false;
    loop {
        let count = match input.read(&mut chunk).await {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) => {
                let stream = if stderr { "stderr" } else { "stdout" };
                let _ = sender
                    .send(Err(ApiError::new(
                        "cli_output_error",
                        format!("Could not read CLI {stream}: {error}"),
                    )))
                    .await;
                return false;
            }
        };
        for byte in &chunk[..count] {
            if *byte == b'\n' {
                let event = output_event(stderr, &line, truncated);
                let failed = event.is_err();
                if sender.send(event).await.is_err() || failed {
                    return false;
                }
                line.clear();
                truncated = false;
            } else if line.len() < line_limit {
                line.push(*byte);
            } else {
                truncated = true;
            }
        }
    }
    if !line.is_empty() || truncated {
        let event = output_event(stderr, &line, truncated);
        let reached_eof = event.is_ok();
        return sender.send(event).await.is_ok() && reached_eof;
    }
    true
}

fn output_event(stderr: bool, line: &[u8], truncated: bool) -> OutputEvent {
    let text = if stderr {
        String::from_utf8_lossy(line).into_owned()
    } else {
        if truncated {
            return Err(ApiError::new(
                "cli_output_error",
                format!(
                    "CLI stdout line exceeds the {} KiB limit. The task result could not be verified",
                    MAX_STDOUT_LINE_BYTES / 1024
                ),
            ));
        }
        std::str::from_utf8(line)
            .map_err(|_| {
                ApiError::new(
                    "cli_output_error",
                    "CLI stdout contains invalid UTF-8. The task result could not be verified",
                )
            })?
            .to_owned()
    };
    Ok((stderr, text, truncated))
}
