use super::{Store, failure};
use crate::process::ProcessIdentity;
use pivor_core::{ApiError, TaskRecord};
use rusqlite::params;
use std::collections::HashSet;

impl Store {
    pub(crate) async fn pending_deepseek_tools(&self) -> Result<HashSet<String>, ApiError> {
        self.run(|connection| {
            let mut statement = connection
                .prepare("SELECT task_id FROM deepseek_pending_tools")
                .map_err(failure)?;
            let rows = statement
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(failure)?;
            rows.map(|row| row.map_err(failure)).collect()
        })
        .await
    }

    pub(crate) async fn clear_task_process(&self, task_id: String) -> Result<(), ApiError> {
        self.run(move |connection| {
            connection
                .execute("DELETE FROM task_processes WHERE task_id=?1", [task_id])
                .map_err(failure)?;
            Ok(())
        })
        .await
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

    pub(crate) async fn task_processes(&self) -> Result<Vec<(String, ProcessIdentity)>, ApiError> {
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
