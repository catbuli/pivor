use crate::service_log;
use pivor_core::{ApiError, CliId, ServiceLogLevel, TaskActivitySummary, TaskKind, TaskRecord};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

mod diagnostics;
mod history;
mod processes;
mod sessions;
mod settings;

pub(crate) use sessions::preview as session_preview;

#[derive(Clone)]
pub struct Store(Arc<Mutex<Connection>>);

const DATABASE_VERSION: u32 = 1;
const DATABASE_APPLICATION_ID: u32 = 0x50495652;

fn initialize(connection: &mut Connection) -> Result<(), ApiError> {
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(failure)?;
    let version: u32 = transaction
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(failure)?;
    let application_id: u32 = transaction
        .query_row("PRAGMA application_id", [], |row| row.get(0))
        .map_err(failure)?;
    match (version, application_id) {
        (0, 0) => {
            let populated: bool = transaction
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%')",
                    [],
                    |row| row.get(0),
                )
                .map_err(failure)?;
            if populated {
                return Err(ApiError::new(
                    "unsupported_database_version",
                    "This database predates the first-release baseline. Use a separate data directory; existing data has not been changed",
                ));
            }
            transaction
                .execute_batch(include_str!("../migrations/001_initial.sql"))
                .map_err(failure)?;
        }
        (DATABASE_VERSION, DATABASE_APPLICATION_ID) => {}
        _ => {
            return Err(ApiError::new(
                "unsupported_database_version",
                format!(
                    "Unsupported database version {version} (application ID {application_id}). This Pivor supports baseline version {DATABASE_VERSION}. Use a separate data directory"
                ),
            ));
        }
    }
    settings::migrate_if_needed(&transaction)?;
    transaction
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS deepseek_pending_tools (
                task_id TEXT PRIMARY KEY NOT NULL REFERENCES tasks(id) ON DELETE CASCADE
            );",
        )
        .map_err(failure)?;
    transaction.commit().map_err(failure)
}

pub(super) fn failure<E: std::fmt::Display + 'static>(error: E) -> ApiError {
    service_log::record(
        ServiceLogLevel::Error,
        "service/storage",
        "Could not access local data",
        Some(format!(
            "storage_error | {}",
            service_log::error_detail(&error)
        )),
    );
    ApiError::new("storage_error", "Could not access local data")
}

impl Store {
    pub async fn open(path: &Path) -> Result<Self, ApiError> {
        let path = path.to_path_buf();
        let connection = service_log::spawn_blocking(move || {
            let mut connection = Connection::open(path).map_err(failure)?;
            connection
                .busy_timeout(std::time::Duration::from_secs(5))
                .map_err(failure)?;
            initialize(&mut connection)?;
            connection
                .execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")
                .map_err(failure)?;
            Ok::<_, ApiError>(connection)
        })
        .await
        .map_err(failure)??;
        Ok(Self(Arc::new(Mutex::new(connection))))
    }

    async fn run<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Connection) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<T, ApiError> {
        let connection = self.0.clone();
        service_log::spawn_blocking(move || {
            let mut connection = connection
                .lock()
                .map_err(|_| failure("The SQLite connection lock is unusable"))?;
            operation(&mut connection)
        })
        .await
        .map_err(failure)?
    }

    #[cfg(test)]
    pub async fn insert(
        &self,
        task: TaskRecord,
        key: Option<String>,
        request: String,
    ) -> Result<(TaskRecord, bool), ApiError> {
        self.insert_plan(task, None, key, request).await
    }

    pub async fn insert_plan(
        &self,
        target: TaskRecord,
        prerequisite: Option<TaskRecord>,
        key: Option<String>,
        request: String,
    ) -> Result<(TaskRecord, bool), ApiError> {
        self.run(move |connection| {
            let transaction = connection.transaction().map_err(failure)?;
            if let Some(key) = &key
                && let Some(previous) = Self::replay_task(&transaction, key, &request)?
            {
                return Ok((previous, false));
            }
            if let Some(prerequisite) = prerequisite {
                Self::insert_task(&transaction, &prerequisite, None, "{}")?;
            }
            Self::insert_task(&transaction, &target, key.as_deref(), &request)?;
            transaction.commit().map_err(failure)?;
            Ok((target, true))
        })
        .await
    }

    fn insert_task(
        connection: &Connection,
        task: &TaskRecord,
        key: Option<&str>,
        request: &str,
    ) -> Result<(), ApiError> {
        connection
            .execute(
                "INSERT INTO tasks(id,idempotency_key,request,data) VALUES(?1,?2,?3,?4)",
                params![
                    task.id,
                    key,
                    request,
                    serde_json::to_string(task).map_err(failure)?
                ],
            )
            .map_err(failure)?;
        Ok(())
    }

    pub async fn save_task(&self, mut task: TaskRecord) -> Result<(), ApiError> {
        task.clear_approval_details();
        self.run(move |connection| Self::update_task(connection, &task))
            .await
    }

    fn update_task(connection: &Connection, task: &TaskRecord) -> Result<(), ApiError> {
        connection
            .execute(
                "UPDATE tasks SET data=?1 WHERE id=?2",
                params![serde_json::to_string(task).map_err(failure)?, task.id],
            )
            .map_err(failure)?;
        Ok(())
    }

    pub async fn idempotent_task(
        &self,
        key: Option<String>,
        request: String,
    ) -> Result<Option<TaskRecord>, ApiError> {
        let Some(key) = key else {
            return Ok(None);
        };
        self.run(move |connection| Self::replay_task(connection, &key, &request))
            .await
    }

    fn replay_task(
        connection: &Connection,
        key: &str,
        request: &str,
    ) -> Result<Option<TaskRecord>, ApiError> {
        history::check_removed_key(connection, key)?;
        let previous: Option<(String, String)> = connection
            .query_row(
                "SELECT request,data FROM tasks WHERE idempotency_key=?1",
                [key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(failure)?;
        match previous {
            Some((previous_request, data)) if previous_request == request => {
                Ok(Some(serde_json::from_str(&data).map_err(failure)?))
            }
            Some(_) => Err(ApiError::new(
                "idempotency_conflict",
                "The same idempotency key was used with different task parameters",
            )),
            None => Ok(None),
        }
    }

    pub async fn latest_session_task(
        &self,
        cli_id: CliId,
        session_id: String,
    ) -> Result<Option<TaskRecord>, ApiError> {
        self.run(move |connection| {
            let data: Option<String> = connection
                .query_row(
                    "SELECT data FROM tasks WHERE json_extract(data, '$.cli_id') = json_extract(?1, '$')
                     AND json_extract(data, '$.provider_session_id') = ?2
                     AND COALESCE(json_extract(data, '$.kind'), 'standard') = ?3
                     ORDER BY rowid DESC LIMIT 1",
                    params![serde_json::to_string(&cli_id).map_err(failure)?, session_id, TaskKind::Standard.as_str()],
                    |row| row.get(0),
                )
                .optional()
                .map_err(failure)?;
            data.map(|data| serde_json::from_str(&data).map_err(failure))
                .transpose()
        })
        .await
    }

    pub(crate) async fn deepseek_session_needs_auto_restore(
        &self,
        session_id: String,
    ) -> Result<bool, ApiError> {
        self.run(move |connection| {
            connection
                .query_row(
                    "SELECT COALESCE(json_extract(data, '$.permission_context.auto_review'), 0)
                     FROM tasks WHERE json_extract(data, '$.cli_id') = 'deepseek'
                     AND json_extract(data, '$.provider_session_id') = ?1
                     AND COALESCE(json_extract(data, '$.kind'), 'standard') = 'standard'
                     AND ((json_extract(data, '$.permission_context.auto_review') = 1
                           AND json_type(data, '$.resolved_model') = 'text'
                           AND COALESCE(json_extract(data, '$.failure.code'), '') <> 'deepseek_auto_review_unavailable')
                          OR json_extract(data, '$.state') = 'succeeded')
                     ORDER BY sequence DESC LIMIT 1",
                    [session_id],
                    |row| row.get(0),
                )
                .optional()
                .map(|used_auto| used_auto.unwrap_or(false))
                .map_err(failure)
        })
        .await
    }

    pub async fn task(&self, id: String) -> Result<TaskRecord, ApiError> {
        self.run(move |connection| {
            let data: Option<String> = connection
                .query_row("SELECT data FROM tasks WHERE id=?1", [id], |row| row.get(0))
                .optional()
                .map_err(failure)?;
            data.map(|data| serde_json::from_str(&data).map_err(failure))
                .unwrap_or_else(|| Err(ApiError::new("task_not_found", "Task not found")))
        })
        .await
    }

    pub(crate) async fn unfinished_tasks(&self) -> Result<Vec<TaskRecord>, ApiError> {
        self.records(
            "SELECT data FROM tasks WHERE json_extract(data, '$.state') IN
             ('queued','starting','running','waiting_input','cancelling')",
            [],
        )
        .await
    }

    pub async fn tasks(&self, kind: TaskKind) -> Result<Vec<TaskRecord>, ApiError> {
        self.records(
            "SELECT data FROM tasks WHERE COALESCE(json_extract(data, '$.kind'), 'standard') = ?1
             ORDER BY rowid DESC LIMIT 100",
            [kind.as_str()],
        )
        .await
    }

    pub async fn task_activity(
        &self,
        kind: TaskKind,
    ) -> Result<Vec<(String, TaskActivitySummary)>, ApiError> {
        self.run(move |connection| {
            let mut statement = connection
                .prepare(
                    "SELECT json_extract(data,'$.created_at'), json_object(
                        'id', id,
                        'kind', COALESCE(json_extract(data,'$.kind'), 'standard'),
                        'session_id', COALESCE(json_extract(data,'$.session_id'), ''),
                        'cli_id', json_extract(data,'$.cli_id'),
                        'agent_id', json_extract(data,'$.agent_id'),
                        'agent_name', json_extract(data,'$.agent_name'),
                        'caller', data -> '$.caller',
                        'is_resume', json(CASE WHEN json_extract(data,'$.parent_task_id') IS NULL THEN 'false' ELSE 'true' END),
                        'state', json_extract(data,'$.state'),
                        'failure_category', json_extract(data,'$.failure.category'),
                        'updated_at', json_extract(data,'$.updated_at'),
                        'prompt_preview', data -> '$.prompt'
                    ), json_extract(data,'$.started_at') IS NOT NULL,
                    EXISTS(SELECT 1 FROM task_processes WHERE task_id = tasks.id),
                    json_extract(data,'$.failure.code')
                    FROM tasks WHERE COALESCE(json_extract(data, '$.kind'), 'standard') = ?1
                    ORDER BY rowid DESC LIMIT 100",
                )
                .map_err(failure)?;
            let rows = statement
                .query_map([kind.as_str()], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, bool>(2)?,
                        row.get::<_, bool>(3)?,
                        row.get::<_, Option<String>>(4)?,
                    ))
                })
                .map_err(failure)?;
            rows.map(|row| {
                let (created_at, data, started, process_pending, failure_code) = row.map_err(failure)?;
                let mut activity: TaskActivitySummary = serde_json::from_str(&data).map_err(failure)?;
                activity.stop_unconfirmed = crate::adapters::stop_unconfirmed(
                    activity.cli_id,
                    activity.state,
                    started,
                    process_pending,
                    failure_code.as_deref(),
                );
                if let Some((offset, _)) = activity
                    .prompt_preview
                    .char_indices()
                    .nth(TaskActivitySummary::PROMPT_PREVIEW_LENGTH)
                {
                    activity.prompt_preview.truncate(offset);
                }
                Ok((created_at, activity))
            })
            .collect()
        })
        .await
    }

    async fn records(
        &self,
        query: &'static str,
        parameters: impl rusqlite::Params + Send + 'static,
    ) -> Result<Vec<TaskRecord>, ApiError> {
        self.run(move |connection| {
            let mut statement = connection.prepare(query).map_err(failure)?;
            let rows = statement
                .query_map(parameters, |row| row.get::<_, String>(0))
                .map_err(failure)?;
            rows.map(|row| serde_json::from_str(&row.map_err(failure)?).map_err(failure))
                .collect()
        })
        .await
    }
}

#[cfg(test)]
#[path = "storage_tests.rs"]
mod tests;
