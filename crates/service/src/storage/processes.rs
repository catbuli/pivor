use super::{Store, failure};
use crate::{
    process::{OrphanCleanupOutcome, ProcessIdentity, terminate_orphaned_processes},
    service_log,
};
use pivor_core::{
    ApiError, ContextSummaryReason, ContextSummaryStatus, ServiceLogLevel, TaskRecord, TaskState,
};
use rusqlite::params;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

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

impl Store {
    pub(super) async fn recover_processes(&self, data_dir: &Path) -> Result<(), ApiError> {
        let tasks = self.records("SELECT data FROM tasks WHERE json_extract(data, '$.state') IN ('queued','starting','running','waiting_input','cancelling')", []).await?;
        let pending_deepseek_tools = self
            .run(|connection| {
                let mut statement = connection
                    .prepare("SELECT task_id FROM deepseek_pending_tools")
                    .map_err(failure)?;
                let rows = statement
                    .query_map([], |row| row.get::<_, String>(0))
                    .map_err(failure)?;
                rows.map(|row| row.map_err(failure))
                    .collect::<Result<HashSet<_>, _>>()
            })
            .await?;
        let (ids, identities): (Vec<_>, Vec<_>) = self.task_processes().await?.into_iter().unzip();
        let outcomes =
            service_log::spawn_blocking(move || terminate_orphaned_processes(identities))
                .await
                .map_err(failure)?;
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
                self.save_task_and_clear_process(task.clone()).await?;
            } else {
                self.save_task(task.clone()).await?;
            }
            crate::ipc::mark_done(data_dir, &task);
        }
        for (task_id, outcome) in outcomes {
            log_recovery(Some(&outcome), format!("task_id={task_id}"));
            if cleanup_confirmed(&outcome) {
                self.run(move |connection| {
                    connection
                        .execute("DELETE FROM task_processes WHERE task_id=?1", [task_id])
                        .map_err(failure)?;
                    Ok(())
                })
                .await?;
            }
        }
        Ok(())
    }

    pub async fn set_deepseek_tool_pending(
        &self,
        task_id: String,
        pending: bool,
    ) -> Result<(), ApiError> {
        self.run(move |connection| {
            let query = if pending {
                "INSERT OR IGNORE INTO deepseek_pending_tools(task_id) VALUES(?1)"
            } else {
                "DELETE FROM deepseek_pending_tools WHERE task_id=?1"
            };
            connection.execute(query, [task_id]).map_err(failure)?;
            Ok(())
        })
        .await
    }

    pub async fn unconfirmed_deepseek_tasks(&self) -> Result<Vec<TaskRecord>, ApiError> {
        self.records(
            "SELECT data FROM tasks WHERE json_extract(data, '$.cli_id') = 'deepseek'
             AND json_extract(data, '$.state') = 'interrupted'
             AND json_extract(data, '$.failure.code') = ?1",
            [crate::adapters::deepseek::UNCONFIRMED_STOP_CODE],
        )
        .await
    }

    pub async fn save_task_process(
        &self,
        task_id: String,
        identity: ProcessIdentity,
    ) -> Result<(), ApiError> {
        self.run(move |connection| {
            connection
                .execute(
                    "INSERT INTO task_processes(task_id,pid,pgid,started_at_us) VALUES(?1,?2,?3,?4) ON CONFLICT(task_id) DO UPDATE SET pid=excluded.pid,pgid=excluded.pgid,started_at_us=excluded.started_at_us",
                    params![
                        task_id,
                        identity.pid,
                        identity.pgid,
                        identity.started_at_us.map(|value| value as i64)
                    ],
                )
                .map_err(failure)?;
            Ok(())
        })
        .await
    }

    pub async fn save_task_and_clear_process(&self, task: TaskRecord) -> Result<(), ApiError> {
        self.run(move |connection| {
            let transaction = connection.transaction().map_err(failure)?;
            Self::update_task(&transaction, &task)?;
            transaction
                .execute("DELETE FROM task_processes WHERE task_id=?1", [&task.id])
                .map_err(failure)?;
            transaction.commit().map_err(failure)
        })
        .await
    }

    pub(super) async fn task_processes(&self) -> Result<Vec<(String, ProcessIdentity)>, ApiError> {
        self.run(|connection| {
            let mut statement = connection
                .prepare("SELECT task_id,pid,pgid,started_at_us FROM task_processes")
                .map_err(failure)?;
            let rows = statement
                .query_map([], |row| {
                    let started_at_us: Option<i64> = row.get(3)?;
                    Ok((
                        row.get(0)?,
                        ProcessIdentity {
                            pid: row.get(1)?,
                            pgid: row.get(2)?,
                            started_at_us: started_at_us
                                .and_then(|value| u64::try_from(value).ok()),
                        },
                    ))
                })
                .map_err(failure)?;
            rows.map(|row| row.map_err(failure)).collect()
        })
        .await
    }
}
