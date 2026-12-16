use super::{Active, TaskManager, inputs, validation};
use crate::{
    adapters::{self, RolloutLookup},
    clis,
    executables::ExecutableEnvironment,
    process::ManagedChild,
    service_log,
};
use pivor_core::*;
use std::{path::Path, sync::atomic::Ordering, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    time::Instant,
};

const MAX_STDOUT_LINE_BYTES: usize = 2 * MAX_LOG_BYTES;
const MAX_EVENT_TEXT_BYTES: usize = 512;
const STREAM_UPDATE_INTERVAL: Duration = Duration::from_millis(100);
type OutputEvent = Result<(bool, String, bool), ApiError>;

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
    receiver: &mut Option<tokio::sync::mpsc::Receiver<clis::ResolvedSettings>>,
) -> Option<clis::ResolvedSettings> {
    match receiver {
        Some(receiver) => receiver.recv().await,
        None => std::future::pending().await,
    }
}

fn sync_resolved_settings(
    record: &mut TaskRecord,
    parsed: &clis::ParsedOutput,
    rollout: &clis::ResolvedSettings,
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
    pub source_context: Option<serde_json::Value>,
}

async fn inactivity_elapsed(since: Instant, seconds: Option<u32>) -> u32 {
    let Some(seconds) = seconds else {
        return std::future::pending().await;
    };
    tokio::time::sleep_until(since + Duration::from_secs(seconds.into())).await;
    seconds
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
        state: TaskState,
    ) -> Result<(), ApiError> {
        let mut record = active.record.lock().await;
        record.state = if active.cancel.is_cancelled() && !state.is_terminal() {
            TaskState::Cancelling
        } else {
            state
        };
        record.updated_at = crate::now();
        if state == TaskState::Starting {
            record.started_at = Some(record.updated_at.clone());
        }
        if record.state.is_terminal() {
            record.finished_at = Some(record.updated_at.clone());
        }
        let result = if record.state.is_terminal() {
            self.persist_finished_task(active, &mut record, true, None)
                .await
        } else {
            self.0.store.save_task(record.clone()).await?;
            if record.state == TaskState::Running {
                service_log::record(
                    ServiceLogLevel::Info,
                    "service/task",
                    "Task started",
                    Some(service_log::task_detail(&record)),
                );
            }
            self.publish(&record, None);
            Ok(())
        };
        active.changed.notify_waiters();
        result
    }

    pub(super) async fn finish_execution(&self, active: &Active, result: Result<(), ApiError>) {
        let mut task = active.record.lock().await;
        let persisted = match result {
            Ok(()) => true,
            Err(error) if !task.state.is_terminal() => {
                task.state = TaskState::Failed;
                if error.code == "zcode_login_required" {
                    task.failure = Some(crate::task_failure::from_message(
                        &error.message,
                        TaskFailureSource::Service,
                        TaskFailureCategory::Authentication,
                    ));
                }
                task.error = Some(error.message);
                task.updated_at = crate::now();
                task.finished_at = Some(task.updated_at.clone());
                self.persist_finished_task(active, &mut task, true, Some(&error.code))
                    .await
                    .is_ok()
            }
            Err(_) => false,
        };
        let id = task.id.clone();
        drop(task);
        self.0.scheduler.lock().await.release(&id);
        self.0.schedule_changed.notify_waiters();
        if persisted {
            self.0.active.lock().await.remove(&id);
        } else {
            active.persistence_failed.store(true, Ordering::Relaxed);
        }
        active.changed.notify_waiters();
    }

    async fn persist_finished_task(
        &self,
        active: &Active,
        task: &mut TaskRecord,
        cleanup_confirmed: bool,
        code: Option<&str>,
    ) -> Result<(), ApiError> {
        task.clear_approval_details();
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
        result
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
        registered: tokio::sync::oneshot::Sender<()>,
    ) -> Result<(), ApiError> {
        let mut registered = Some(registered);
        let id = active.record.lock().await.id.clone();
        loop {
            let changed = self.0.schedule_changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            if active.cancel.is_cancelled() {
                return self.transition(active, TaskState::Cancelled).await;
            }
            if self.0.scheduler.lock().await.acquire(&id) {
                self.0.schedule_changed.notify_waiters();
                break;
            }
            if let Some(registered) = registered.take() {
                let _ = registered.send(());
            }
            tokio::select! {
                _ = changed => {},
                _ = active.cancel.cancelled() => return self.transition(active, TaskState::Cancelled).await,
            }
        }
        if let Some(registered) = registered.take() {
            let _ = registered.send(());
        }
        if active.cancel.is_cancelled() {
            return self.transition(active, TaskState::Cancelled).await;
        }
        self.transition(active, TaskState::Starting).await?;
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
            mut source_context,
        } = execution;
        if let Some(record) = handoff {
            let data_dir = self.0.data_dir.clone();
            let cwd = execution_cwd.to_owned();
            source_context = service_log::spawn_blocking(move || {
                super::handoff::prepare_execution(&data_dir, &record, &cwd, &mut source_context)?;
                Ok::<_, ApiError>(source_context)
            })
            .await
            .map_err(crate::internal)??;
        }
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
        inputs::attach_references(
            &mut request,
            instructions.as_deref(),
            source_context.as_ref(),
        )?;
        let clis::PreparedCommand {
            mut command,
            temporary_file,
            resolved_settings,
        } = tokio::select! {
            biased;
            _ = active.cancel.cancelled() => return self.transition(active, TaskState::Cancelled).await,
            result = clis::prepare_cli_command(
                config,
                &request,
                execution_cwd,
                session_id.as_deref(),
                environment,
                &self.0.data_dir,
            ) => result?,
        };
        let rollout_lookup = RolloutLookup::for_execution(config, environment, execution_cwd);
        command.env("PIVOR_PARENT_TASK_ID", &id);
        let mut process = if config.interactive_approval {
            ManagedChild::spawn_with_stdin(command, std::process::Stdio::piped())
        } else {
            ManagedChild::spawn(command)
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
        let mut timeout_cleanup = None;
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
            let _readers = OutputReaders([
                tokio::spawn(read_lines(stdout, sender.clone(), false)),
                tokio::spawn(read_lines(stderr, sender.clone(), true)),
            ]);
            drop(sender);
            let mut parsed = clis::ParsedOutput {
                resolved_model: resolved_settings.model,
                resolved_reasoning_effort: resolved_settings.reasoning_effort,
                output_schema: request.output_schema.is_some(),
                ..Default::default()
            };
            let mut rollout_settings = clis::ResolvedSettings::default();
            sync_resolved_settings(&mut *active.record.lock().await, &parsed, &rollout_settings);
            self.transition(active, TaskState::Running).await?;
            let mut log = tokio::fs::File::create(self.log_path(&id))
                .await
                .map_err(crate::internal)?;
            let mut log_bytes = 0usize;
            let mut rollout_updates = None;
            let mut rollout_started = false;
            let mut channel = if config.interactive_approval {
                Some(super::approvals::Channel::open(
                    self, active, process.child.stdin.take(), config, &request,
                    execution_cwd, session_id.as_deref(),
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
            loop {
                if ended.is_some() && !output_open {
                    break;
                }
                let expires = channel.as_ref().and_then(|c| c.deadline());
                let waiting = channel.as_ref().is_some_and(|c| c.waiting_for_input());
                tokio::select! {
                    biased;
                    _ = active.cancel.cancelled() => { stop_reason = Some("cancelled"); break; }
                    status = process.wait_for_exit_and_terminate(), if ended.is_none() => {
                        ended = Some(status.map_err(crate::internal)?);
                    }
                    _ = inactivity_elapsed(last_output, request.timeout_secs), if ended.is_none() => {
                        stop_reason = Some("timeout");
                        break;
                    }
                    _ = tokio::time::sleep_until(expires.unwrap_or_else(Instant::now)), if expires.is_some() => {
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
                        } else if log_bytes < MAX_LOG_BYTES {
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
                        record.provider_session_id = session_id.clone().or_else(|| parsed.session_id.clone());
                        let bounded_len = parsed.answer.floor_char_boundary(MAX_OUTPUT_BYTES);
                        record.output = parsed.answer[..bounded_len].to_owned();
                        record.output_truncated |= truncated || parsed.truncated || parsed.answer.len() > bounded_len;
                        let occurred_at = crate::now();
                        let steps = if stderr { Vec::new() } else { std::mem::take(&mut parsed.steps) };
                        let event_sequence = if adapters::retains_event(config.id, &kind, &steps) {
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
                channel.cancel().await;
                if ended.is_none() {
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
            log.flush().await.map_err(crate::internal)?;
            Ok::<_, ApiError>((ended, stop_reason, parsed, stderr_summary, rollout_settings))
        }
        .await;
        let cleanup = match timeout_cleanup {
            Some(result) => result,
            None => process.terminate_process_tree().await,
        };
        drop(temporary_file);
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
            sync_resolved_settings(&mut record, &parsed, &rollout_settings);
            record.validation = active
                .validator
                .as_ref()
                .map(|validator| validation::check(validator, &parsed, stop_reason));
            self.save_task_output(&mut record, std::mem::take(&mut parsed.answer))
                .await?;
            record.output_source_truncated = Some(parsed.truncated);
            Ok::<_, ApiError>((ended, stop_reason, parsed, stderr_summary))
        }
        .await;
        let (ended, stop_reason, parsed, stderr_summary) = match result {
            Ok(result) => result,
            Err(error) => {
                record.state = TaskState::Failed;
                record.error = Some(task_cleanup_error(Some(error.message), &cleanup));
                record.updated_at = crate::now();
                record.finished_at = Some(record.updated_at.clone());
                let persisted = self
                    .persist_finished_task(active, &mut record, cleanup.is_ok(), Some(&error.code))
                    .await;
                active.changed.notify_waiters();
                return persisted;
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
        record.provider_session_id = session_id.clone().or_else(|| parsed.session_id.clone());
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
            Some("cancelled") => None,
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
        record.state = if unconfirmed.is_some() {
            TaskState::Interrupted
        } else if cleanup.is_err() {
            TaskState::Failed
        } else if stop_reason == Some("cancelled") {
            TaskState::Cancelled
        } else if record.error.is_some() {
            TaskState::Failed
        } else {
            TaskState::Succeeded
        };
        record.updated_at = crate::now();
        record.finished_at = Some(record.updated_at.clone());
        let persisted = self
            .persist_finished_task(active, &mut record, cleanup.is_ok(), stop_reason)
            .await;
        active.changed.notify_waiters();
        persisted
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
) {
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
                return;
            }
        };
        for byte in &chunk[..count] {
            if *byte == b'\n' {
                let event = output_event(stderr, &line, truncated);
                let failed = event.is_err();
                if sender.send(event).await.is_err() || failed {
                    return;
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
        let _ = sender.send(output_event(stderr, &line, truncated)).await;
    }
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
