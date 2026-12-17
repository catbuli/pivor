use super::{
    ExecutionCompletion, ExecutionSettlement,
    outcome::{self, ExitUpdate, OutcomeEvidence},
};
#[cfg(test)]
use super::{take_matching_gate, wait_for_execution_gate};
use crate::{
    manager::{Active, TaskManager, orchestration},
    service_log,
};
use pivor_core::{
    ApiError, OutputValidation, ServiceLogLevel, TaskFailureCategory, TaskFailureSource,
    TaskRecord, TaskState,
};
use std::{sync::atomic::Ordering, time::Duration};
use tokio::sync::oneshot;

impl TaskManager {
    pub(in crate::manager) async fn cancel_before_execution(
        &self,
        active: &Active,
    ) -> ExecutionSettlement {
        let mut record = active.record.lock().await;
        self.persist_finished_task(active, &mut record, OutcomeEvidence::CancelledBeforeSpawn)
            .await
    }

    pub(in crate::manager) async fn finish_execution(
        &self,
        active: &Active,
        result: Result<ExecutionSettlement, ApiError>,
        completion: Option<oneshot::Sender<ExecutionCompletion>>,
    ) {
        let mut task = active.record.lock().await;
        let settlement = match result {
            Ok(settlement) => settlement,
            Err(error) => {
                let evidence = OutcomeEvidence::BeforeSpawnError {
                    cancel_requested: active.cancel.is_cancelled(),
                    error,
                };
                self.persist_finished_task(active, &mut task, evidence)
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

    pub(super) async fn persist_finished_task(
        &self,
        active: &Active,
        task: &mut TaskRecord,
        evidence: OutcomeEvidence<'_>,
    ) -> ExecutionSettlement {
        let outcome = outcome::decide(evidence, task.error.take(), task.failure.take());
        task.state = outcome.state;
        task.error = outcome.error;
        task.failure = outcome.failure;
        if let ExitUpdate::Set(code) = outcome.exit {
            task.exit_code = code;
        }
        let code = outcome.log_code.as_deref();
        task.updated_at = crate::now();
        task.finished_at = Some(task.updated_at.clone());
        task.queue_position = None;
        task.queue_wait_reason = None;
        task.clear_approval_details();
        orchestration::settle_pending_summary(task);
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
        let mut result = self
            .save_finished_task(task, outcome.process_cleanup_confirmed)
            .await;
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
            result = self
                .save_finished_task(task, outcome.process_cleanup_confirmed)
                .await;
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
            cleanup_confirmed: outcome.execution_cleanup_confirmed,
            persisted: result.is_ok(),
        }
    }

    async fn save_finished_task(
        &self,
        task: &TaskRecord,
        process_cleanup_confirmed: bool,
    ) -> Result<(), ApiError> {
        if process_cleanup_confirmed {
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
}
