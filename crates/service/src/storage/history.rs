use super::{Store, failure};
use pivor_core::ApiError;
use rusqlite::{Connection, params};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
};

pub struct HistoryCandidates {
    pub task_ids: HashSet<String>,
    pub session_count: u32,
    pub skipped_worktree_sessions: u32,
}

pub(super) fn check_removed_key(connection: &Connection, key: &str) -> Result<(), ApiError> {
    let removed: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM removed_task_keys WHERE key=?1)",
            [key],
            |row| row.get(0),
        )
        .map_err(failure)?;
    if removed {
        return Err(ApiError::new(
            "task_history_removed",
            "Task history for this idempotency key was removed. The original task will not run again. Use a new key to start a new task",
        ));
    }
    Ok(())
}

fn candidates(
    connection: &Connection,
    before: &str,
    protected: &[String],
) -> Result<HistoryCandidates, ApiError> {
    let mut statement = connection.prepare("
WITH protected AS (
  SELECT value AS id FROM json_each(?2)
  UNION
  SELECT json_extract(data, '$.handoff.summary_task_id') FROM tasks
  WHERE json_extract(data, '$.state') NOT IN ('succeeded','failed','cancelled','interrupted')
    AND json_extract(data, '$.handoff.summary_task_id') IS NOT NULL
), eligible AS (
  SELECT json_extract(data,'$.session_id') AS session_id
  FROM tasks
  GROUP BY json_extract(data,'$.session_id')
  HAVING SUM(json_extract(data,'$.state') NOT IN ('succeeded','failed','cancelled','interrupted')) = 0
    AND MAX(julianday(COALESCE(json_extract(data,'$.finished_at'), json_extract(data,'$.updated_at')))) < julianday(?1)
    AND SUM(id IN (SELECT id FROM protected)) = 0
    AND SUM(EXISTS(SELECT 1 FROM task_processes WHERE task_id = tasks.id)) = 0
)
SELECT id,json_extract(data,'$.session_id'),json_extract(data,'$.worktree_path') FROM tasks
WHERE json_extract(data,'$.session_id') IN (SELECT session_id FROM eligible)").map_err(failure)?;
    let rows = statement
        .query_map(
            params![before, serde_json::to_string(protected).map_err(failure)?],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .map_err(failure)?;
    let mut sessions = HashMap::<String, Vec<String>>::new();
    let mut skipped_sessions = HashSet::new();
    let mut worktree_present = HashMap::new();
    for row in rows {
        let (id, session, worktree) = row.map_err(failure)?;
        if skipped_sessions.contains(&session) {
            continue;
        }
        if let Some(path) = worktree
            && *worktree_present.entry(path.clone()).or_insert_with(|| {
                !matches!(fs::symlink_metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound)
            })
        {
            sessions.remove(&session);
            skipped_sessions.insert(session);
        } else {
            sessions.entry(session).or_default().push(id);
        }
    }
    Ok(HistoryCandidates {
        session_count: sessions.len() as u32,
        task_ids: sessions.into_values().flatten().collect(),
        skipped_worktree_sessions: skipped_sessions.len() as u32,
    })
}

impl Store {
    pub async fn history_counts(&self) -> Result<(u32, u32), ApiError> {
        self.run(|connection| {
            connection
                .query_row(
                    "SELECT count(*),count(DISTINCT json_extract(data,'$.session_id')) FROM tasks",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .map_err(failure)
        })
        .await
    }

    pub async fn history_candidates(
        &self,
        before: String,
        protected: Vec<String>,
    ) -> Result<HistoryCandidates, ApiError> {
        self.run(move |connection| candidates(connection, &before, &protected))
            .await
    }

    pub async fn task_ids(&self) -> Result<HashSet<String>, ApiError> {
        self.run(|connection| {
            let mut statement = connection
                .prepare("SELECT id FROM tasks")
                .map_err(failure)?;
            let rows = statement
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(failure)?;
            rows.map(|row| row.map_err(failure)).collect()
        })
        .await
    }

    pub async fn cleanup_history(
        &self,
        before: String,
        protected: Vec<String>,
    ) -> Result<(HistoryCandidates, bool), ApiError> {
        self.run(move |connection| {
            let transaction = connection.transaction().map_err(failure)?;
            let selected = candidates(&transaction, &before, &protected)?;
            let ids = serde_json::to_string(&selected.task_ids).map_err(failure)?;
            transaction.execute("INSERT OR IGNORE INTO removed_task_keys(key) SELECT idempotency_key FROM tasks WHERE id IN (SELECT value FROM json_each(?1)) AND idempotency_key IS NOT NULL", [&ids]).map_err(failure)?;
            transaction.execute("DELETE FROM tasks WHERE id IN (SELECT value FROM json_each(?1))", [&ids]).map_err(failure)?;
            transaction.commit().map_err(failure)?;
            let compacted = !selected.task_ids.is_empty() && connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM; PRAGMA wal_checkpoint(TRUNCATE);").is_ok();
            Ok((selected, compacted))
        }).await
    }
}
