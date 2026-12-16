use super::{
    Active, TaskManager,
    execution::{ExecutionCompletion, ExecutionRequest, ExecutionSettlement},
    registration::RegisteredTask,
    require_task_kind,
};
use crate::service_log;
use pivor_core::*;
use tokio::sync::oneshot;

pub(super) type PrerequisiteCallback =
    Box<dyn FnOnce(&mut TaskRecord, &mut ExecutionRequest, Option<ExecutionCompletion>) + Send>;

pub(super) struct PrerequisiteHandle {
    id: String,
    completion: oneshot::Receiver<ExecutionCompletion>,
    callback: Option<PrerequisiteCallback>,
}

impl PrerequisiteHandle {
    pub(super) fn new(
        id: String,
        completion: oneshot::Receiver<ExecutionCompletion>,
        callback: Option<PrerequisiteCallback>,
    ) -> Self {
        Self {
            id,
            completion,
            callback,
        }
    }
}

impl TaskManager {
    pub(super) fn spawn_execution(
        &self,
        task: RegisteredTask,
        prerequisite: Option<PrerequisiteHandle>,
        completion: Option<oneshot::Sender<ExecutionCompletion>>,
    ) {
        let manager = self.clone();
        let active = task.active.clone();
        tokio::spawn(async move {
            manager
                .with_service_log(async {
                    let result = match prerequisite {
                        Some(handle) => manager.run_dependent_task(task, handle).await,
                        None => manager.run_registered_task(task).await,
                    };
                    manager.finish_execution(&active, result, completion).await;
                })
                .await;
        });
    }

    async fn run_dependent_task(
        &self,
        mut target: RegisteredTask,
        handle: PrerequisiteHandle,
    ) -> Result<ExecutionSettlement, ApiError> {
        let PrerequisiteHandle {
            id,
            completion,
            callback,
        } = handle;
        let result = tokio::select! {
            biased;
            _ = target.active.cancel.cancelled() => {
                return Ok(self.cancel_before_execution(&target.active).await);
            }
            result = completion => result.ok(),
        };
        if result
            .as_ref()
            .is_none_or(|result| !result.cleanup_confirmed || !result.persisted)
        {
            service_log::record(
                ServiceLogLevel::Warn,
                "service/task",
                "Prerequisite finished without full settlement",
                result
                    .as_ref()
                    .map(|result| service_log::task_detail(&result.task)),
            );
        }
        {
            let mut record = target.active.record.lock().await;
            if record.state != TaskState::Queued || target.active.cancel.is_cancelled() {
                drop(record);
                return Ok(self.cancel_before_execution(&target.active).await);
            }
            let resolved = callback.is_some();
            if let Some(callback) = callback {
                callback(&mut record, &mut target.execution, result);
                record.updated_at = crate::now();
                if let Err(error) = self.0.store.save_task(record.clone()).await {
                    service_log::record(
                        ServiceLogLevel::Warn,
                        "service/task",
                        "Could not persist prerequisite resolution before starting the target",
                        Some(format!(
                            "{} | {}",
                            service_log::task_detail(&record),
                            error.code
                        )),
                    );
                    if let Some(handoff) = &mut record.handoff {
                        handoff.summary_status = Some(ContextSummaryStatus::Fallback);
                        handoff.summary_reason = Some(ContextSummaryReason::Unavailable);
                    }
                    target.execution.handoff_summary = None;
                }
            }
            if !self
                .0
                .scheduler
                .lock()
                .await
                .resolve_dependency(&record.id, &id)
            {
                return Err(crate::internal(
                    "Queued task prerequisite could not be resolved",
                ));
            }
            if resolved {
                let mut snapshot = record.clone();
                self.fill_queue_status(&mut snapshot).await;
                self.publish(&snapshot, None);
                target.active.changed.notify_waiters();
            }
        }
        self.0.schedule_changed.notify_waiters();
        self.run_registered_task(target).await
    }

    async fn run_registered_task(
        &self,
        task: RegisteredTask,
    ) -> Result<ExecutionSettlement, ApiError> {
        let active = &task.active;
        loop {
            let changed = self.0.schedule_changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            {
                let mut record = active.record.lock().await;
                if record.state != TaskState::Queued || active.cancel.is_cancelled() {
                    drop(record);
                    return Ok(self.cancel_before_execution(active).await);
                }
                if !self.0.stopping.is_cancelled()
                    && self.0.scheduler.lock().await.acquire(&record.id)
                {
                    self.0.schedule_changed.notify_waiters();
                    self.transition(active, &mut record, TaskState::Starting)
                        .await?;
                    break;
                }
            }
            tokio::select! {
                biased;
                _ = active.cancel.cancelled() => return Ok(self.cancel_before_execution(active).await),
                _ = changed => {}
            }
        }
        self.execute(
            active,
            &task.config,
            task.execution,
            &task.execution_cwd,
            &task.environment,
        )
        .await
    }

    pub(super) async fn request_cancellation(
        &self,
        active: &Active,
        kind: Option<TaskKind>,
    ) -> Result<TaskRecord, ApiError> {
        let mut record = active.record.lock().await;
        require_task_kind(&record, kind)?;
        if record.state.is_terminal() || record.state == TaskState::Cancelling {
            return Ok(record.clone());
        }
        let prerequisite = active
            .prerequisite
            .as_ref()
            .and_then(std::sync::Weak::upgrade);
        let mut prerequisite_record = match &prerequisite {
            Some(prerequisite) => Some(prerequisite.record.lock().await),
            None => None,
        };
        active.cancel.cancel();
        record.clear_approval_details();
        let result = self
            .transition(active, &mut record, TaskState::Cancelling)
            .await;
        if let Some((prerequisite, child)) = prerequisite.as_ref().zip(prerequisite_record.as_mut())
            && !child.state.is_terminal()
            && child.state != TaskState::Cancelling
        {
            child.clear_approval_details();
            let child_result = self
                .transition(prerequisite, child, TaskState::Cancelling)
                .await;
            result.and(child_result)?;
        } else {
            result?;
        }
        Ok(record.clone())
    }
}

pub(super) fn settle_pending_summary(task: &mut TaskRecord) {
    if let Some(handoff) = &mut task.handoff
        && handoff.summary_status == Some(ContextSummaryStatus::Pending)
    {
        handoff.summary_status = Some(ContextSummaryStatus::Aborted);
        handoff.summary_reason = Some(if task.state == TaskState::Cancelled {
            ContextSummaryReason::Cancelled
        } else {
            ContextSummaryReason::ExecutionFailed
        });
    }
}
