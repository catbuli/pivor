use crate::{
    process::{OrphanCleanupOutcome, terminate_orphaned_processes},
    service_log,
    storage::Store,
};
use pivor_core::{
    ApiError, ContextSummaryReason, ContextSummaryStatus, ServiceLogLevel, TaskState,
};
use std::{collections::HashMap, path::Path};

fn recovery_error(outcome: OrphanCleanupOutcome) -> String {
    match outcome {
        OrphanCleanupOutcome::Terminated => {
            "The background service exited unexpectedly. The leftover process group was cleaned up. The task was not replayed".into()
        }
        OrphanCleanupOutcome::AlreadyExited => {
            "The background service exited unexpectedly. The leftover process group had already exited. The task was not replayed".into()
        }
        OrphanCleanupOutcome::IdentityMismatch => {
            "The background service exited unexpectedly. The leftover process identity changed, so no process was forcibly stopped. The task was not replayed".into()
        }
        OrphanCleanupOutcome::Unavailable => {
            "The background service exited unexpectedly. The leftover process group could not be verified. Check for processes still running. The task was not replayed".into()
        }
        OrphanCleanupOutcome::Failed(reason) => {
            format!("The background service exited unexpectedly. Cleanup of the leftover process failed ({reason}). The task was not replayed")
        }
    }
}

fn log_recovery(outcome: Option<&OrphanCleanupOutcome>, detail: String) {
    let (level, message) = match outcome {
        Some(OrphanCleanupOutcome::Terminated) => {
            (ServiceLogLevel::Info, "Leftover process group cleaned up")
        }
        Some(OrphanCleanupOutcome::AlreadyExited) => (
            ServiceLogLevel::Info,
            "Leftover process group already exited",
        ),
        Some(OrphanCleanupOutcome::IdentityMismatch | OrphanCleanupOutcome::Unavailable) => (
            ServiceLogLevel::Warn,
            "Could not verify the identity of the leftover process group",
        ),
        Some(OrphanCleanupOutcome::Failed(_)) => (
            ServiceLogLevel::Error,
            "Could not clean up the leftover process group",
        ),
        None => (
            ServiceLogLevel::Info,
            "Recovered records for interrupted tasks",
        ),
    };
    service_log::record(level, "service/process", message, Some(detail));
}

fn cleanup_confirmed(outcome: &OrphanCleanupOutcome) -> bool {
    matches!(
        outcome,
        OrphanCleanupOutcome::Terminated | OrphanCleanupOutcome::AlreadyExited
    )
}

pub(crate) async fn recover(store: &Store, data_dir: &Path) -> Result<(), ApiError> {
    let tasks = store.unfinished_tasks().await?;
    let pending_deepseek_tools = store.pending_deepseek_tools().await?;
    let (ids, identities): (Vec<_>, Vec<_>) = store.task_processes().await?.into_iter().unzip();
    let outcomes = service_log::spawn_blocking(move || terminate_orphaned_processes(identities))
        .await
        .map_err(crate::storage::failure)?;
    let mut outcomes: HashMap<_, _> = ids.into_iter().zip(outcomes).collect();
    for mut task in tasks {
        let outcome = outcomes.remove(&task.id);
        let clear_process = outcome.as_ref().is_some_and(cleanup_confirmed);
        task.clear_approval_details();
        task.state = TaskState::Interrupted;
        task.queue_position = None;
        task.queue_wait_reason = None;
        if let Some(handoff) = &mut task.handoff
            && handoff.summary_status == Some(ContextSummaryStatus::Pending)
        {
            handoff.summary_status = Some(ContextSummaryStatus::Aborted);
            handoff.summary_reason = Some(ContextSummaryReason::Interrupted);
        }
        task.updated_at = crate::now();
        task.finished_at = Some(task.updated_at.clone());
        log_recovery(outcome.as_ref(), service_log::task_detail(&task));
        task.error = Some(outcome.map_or_else(
            || "The background service exited unexpectedly. The task was not replayed".into(),
            recovery_error,
        ));
        task.failure = task.error.as_deref().map(|message| {
            crate::task_failure::from_message(
                message,
                pivor_core::TaskFailureSource::Service,
                pivor_core::TaskFailureCategory::Interrupted,
            )
        });
        if pending_deepseek_tools.contains(&task.id) {
            crate::adapters::deepseek::record_unconfirmed_stop(&mut task);
        }
        if clear_process {
            store.save_task_and_clear_process(task.clone()).await?;
        } else {
            store.save_task(task.clone()).await?;
        }
        crate::ipc::mark_done(data_dir, &task);
    }
    for (task_id, outcome) in outcomes {
        log_recovery(Some(&outcome), format!("task_id={task_id}"));
        if cleanup_confirmed(&outcome) {
            store.clear_task_process(task_id).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
