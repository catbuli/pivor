use super::{Store, failure};
use pivor_core::{
    ApiError, GetSessionRequest, ListSessionsRequest, SessionDetail, SessionList, SessionSummary,
    SessionTaskSummary, TaskKind, TaskRecord,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;

macro_rules! session_query {
    (summary $tail:literal) => {
        session_query!(
            "json_object(
  'id', grouped.session_id,
  'handoff', json_extract(first.data, '$.handoff'),
  'title', substr(json_extract(first.data, '$.prompt'), 1, 1024),
  'cli_id', json_extract(first.data, '$.cli_id'),
  'agent_id', json_extract(first.data, '$.agent_id'),
  'agent_name', json_extract(first.data, '$.agent_name'),
  'cwd', json_extract(first.data, '$.cwd'),
  'created_at', json_extract(first.data, '$.created_at'),
  'updated_at', json_extract(latest.data, '$.updated_at'),
  'latest_task_id', latest.id,
  'state', json_extract(latest.data, '$.state'),
  'task_count', grouped.task_count,
  'has_native_session', json(CASE WHEN length(trim(COALESCE(json_extract(latest.data, '$.provider_session_id'), ''))) > 0 THEN 'true' ELSE 'false' END)
), grouped.latest_row",
            "JOIN tasks latest ON latest.rowid = grouped.latest_row
",
            $tail
        )
    };
    ($select:literal, $joins:literal, $tail:literal) => {
        concat!(
            "SELECT ",
            $select,
            "
FROM (
  SELECT json_extract(data, '$.session_id') AS session_id,
    min(rowid) AS first_row, max(rowid) AS latest_row, count(*) AS task_count
  FROM tasks
  WHERE rowid <= ?1 AND (?2 IS NULL OR json_extract(data, '$.session_id') = ?2)
    AND COALESCE(json_extract(data, '$.kind'), 'standard') = ?9
  GROUP BY json_extract(data, '$.session_id')
) grouped
JOIN tasks first ON first.rowid = grouped.first_row
",
            $joins,
            "WHERE (?3 IS NULL OR json_extract(first.data, '$.cli_id') = json_extract(?3, '$'))
  AND (?4 IS NULL OR json_extract(first.data, '$.cwd') = ?4)
  AND (?5 IS NULL OR instr(lower(json_extract(first.data, '$.prompt')), lower(?5)) > 0)
  AND (?6 IS NULL OR json_extract(first.data, '$.agent_id') = ?6)",
            $tail
        )
    };
}

const SESSION_QUERY: &str = session_query!(summary "
  AND grouped.latest_row < ?7
ORDER BY grouped.latest_row DESC
LIMIT ?8");

const SESSION_PAGE_QUERY: &str = session_query!(summary "
ORDER BY grouped.latest_row DESC
LIMIT ?7 OFFSET ?8");

const SESSION_COUNT_QUERY: &str = session_query!("count(*)", "", "");

fn limit(value: Option<u32>) -> Result<usize, ApiError> {
    match value.unwrap_or(20) {
        value @ 1..=50 => Ok(value as usize),
        _ => Err(ApiError::new(
            "invalid_request",
            "Page size must be between 1 and 50",
        )),
    }
}

fn validate_session_id(id: &str) -> Result<(), ApiError> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(ApiError::new("invalid_session_id", "Invalid session ID"));
    }
    Ok(())
}

fn cursor_error() -> ApiError {
    ApiError::new(
        "invalid_cursor",
        "Invalid page cursor. Start again from the first page",
    )
}

pub(crate) fn preview(text: &str, limit: usize) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut characters = normalized.chars();
    let mut result: String = characters.by_ref().take(limit).collect();
    if characters.next().is_some() {
        result.pop();
        result.push('…');
    }
    result
}

fn max_row(connection: &Connection) -> Result<i64, ApiError> {
    connection
        .query_row("SELECT COALESCE(max(rowid), 0) FROM tasks", [], |row| {
            row.get(0)
        })
        .map_err(failure)
}

fn summary(data: &str) -> Result<SessionSummary, ApiError> {
    let mut session: SessionSummary = serde_json::from_str(data).map_err(failure)?;
    session.title = preview(&session.title, 80);
    if session.title.is_empty() {
        session.title = "Untitled session".into();
    }
    Ok(session)
}

pub(crate) struct HandoffHistory {
    pub cutoff: i64,
    pub turns: Vec<TaskRecord>,
    pub omitted: usize,
}

impl Store {
    pub(crate) async fn handoff_turns_exist(&self, ids: &[&str]) -> Result<bool, ApiError> {
        let ids = serde_json::to_string(ids).map_err(failure)?;
        self.run(move |connection| {
            connection
                .query_row(
                    "SELECT NOT EXISTS (
                    SELECT 1 FROM json_each(?1) AS selected
                    WHERE NOT EXISTS (
                        SELECT 1 FROM tasks WHERE id = selected.value
                        AND COALESCE(json_extract(data, '$.kind'), 'standard') = ?2
                    )
                )",
                    params![ids, TaskKind::Standard.as_str()],
                    |row| row.get(0),
                )
                .map_err(failure)
        })
        .await
    }

    pub(crate) async fn handoff_history(
        &self,
        session_id: String,
        cutoff_task_id: String,
        recent: u32,
        include_first: bool,
        before: i64,
    ) -> Result<Option<HandoffHistory>, ApiError> {
        self.run(move |connection| {
            let transaction = connection.transaction().map_err(failure)?;
            let kind = TaskKind::Standard.as_str();
            let cutoff: Option<i64> = transaction
                .query_row(
                    "SELECT sequence FROM tasks WHERE id = ?1 AND sequence < ?2
                     AND json_extract(data, '$.session_id') = ?3
                     AND COALESCE(json_extract(data, '$.kind'), 'standard') = ?4",
                    params![cutoff_task_id, before, session_id, kind],
                    |row| row.get(0),
                )
                .optional()
                .map_err(failure)?;
            let Some(cutoff) = cutoff else {
                return Ok(None);
            };
            let first_and_count = if include_first {
                transaction
                    .query_row(
                        "SELECT min(sequence), count(*) FROM tasks
                     WHERE json_extract(data, '$.session_id') = ?1 AND sequence <= ?2
                     AND COALESCE(json_extract(data, '$.kind'), 'standard') = ?3",
                        params![session_id, cutoff, kind],
                        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
                    )
                    .map_err(failure)?
            } else {
                (cutoff, 1)
            };
            let mut statement = transaction
                .prepare(
                    "SELECT sequence, data FROM tasks
                 WHERE json_extract(data, '$.session_id') = ?1 AND sequence <= ?2
                 AND COALESCE(json_extract(data, '$.kind'), 'standard') = ?4
                 ORDER BY sequence DESC LIMIT ?3",
                )
                .map_err(failure)?;
            let rows = statement
                .query_map(params![session_id, cutoff, recent, kind], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(failure)?;
            let mut turns = Vec::new();
            let mut has_first = false;
            for row in rows {
                let (sequence, data) = row.map_err(failure)?;
                let task = serde_json::from_str(&data).map_err(failure)?;
                has_first |= sequence == first_and_count.0;
                if sequence == first_and_count.0 && sequence != cutoff {
                    turns.insert(1, task);
                } else {
                    turns.push(task);
                }
            }
            if !has_first {
                let first: String = transaction
                    .query_row(
                        "SELECT data FROM tasks WHERE sequence = ?1",
                        [first_and_count.0],
                        |row| row.get(0),
                    )
                    .map_err(failure)?;
                turns.insert(1, serde_json::from_str(&first).map_err(failure)?);
            }
            Ok(Some(HandoffHistory {
                cutoff,
                omitted: usize::try_from(first_and_count.1)
                    .map_err(failure)?
                    .saturating_sub(turns.len()),
                turns,
            }))
        })
        .await
    }

    pub async fn latest_turn_for_task(&self, id: String) -> Result<(TaskRecord, bool), ApiError> {
        self.run(move |connection| {
            let (data, pending): (String, bool) = connection
                .query_row(
                    "SELECT data, EXISTS(SELECT 1 FROM task_processes WHERE task_id = tasks.id)
                     FROM tasks WHERE json_extract(data, '$.session_id') =
                        (SELECT json_extract(data, '$.session_id') FROM tasks WHERE id = ?1
                         AND COALESCE(json_extract(data, '$.kind'), 'standard') = ?2)
                     AND COALESCE(json_extract(data, '$.kind'), 'standard') = ?2
                     ORDER BY rowid DESC LIMIT 1",
                    params![id, TaskKind::Standard.as_str()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(failure)?
                .ok_or_else(|| ApiError::new("task_not_found", "Source task not found"))?;
            Ok((serde_json::from_str(&data).map_err(failure)?, pending))
        })
        .await
    }

    pub async fn session_worktree_task(&self, id: String) -> Result<(TaskRecord, bool), ApiError> {
        validate_session_id(&id)?;
        self.run(move |connection| {
            let row: Option<(String, bool)> = connection
                .query_row(
                    "SELECT latest.data, EXISTS(
                        SELECT 1 FROM tasks WHERE json_extract(data, '$.session_id') = ?1
                        AND json_extract(data, '$.state') IN ('queued','starting','running','waiting_input','cancelling')
                    ) OR EXISTS(
                        SELECT 1 FROM task_processes p JOIN tasks t ON p.task_id = t.id
                        WHERE json_extract(t.data, '$.worktree_path') = json_extract(latest.data, '$.worktree_path')
                    ) OR EXISTS(
                        SELECT 1 FROM tasks t
                        WHERE json_extract(t.data, '$.worktree_path') = json_extract(latest.data, '$.worktree_path')
                        AND json_extract(t.data, '$.cli_id') = 'deepseek'
                        AND json_extract(t.data, '$.state') = 'interrupted'
                        AND json_extract(t.data, '$.failure.code') = ?2
                    ) FROM tasks latest WHERE json_extract(latest.data, '$.session_id') = ?1
                    ORDER BY rowid DESC LIMIT 1",
                    params![id, crate::adapters::deepseek::UNCONFIRMED_STOP_CODE],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(failure)?;
            let (data, active) =
                row.ok_or_else(|| ApiError::new("session_not_found", "Session not found"))?;
            Ok((serde_json::from_str(&data).map_err(failure)?, active))
        })
        .await
    }

    pub async fn sessions(
        &self,
        mut request: ListSessionsRequest,
        kind: TaskKind,
    ) -> Result<SessionList, ApiError> {
        let limit = limit(request.limit)?;
        if request.cursor.is_some() && request.page.is_some() {
            return Err(ApiError::new(
                "invalid_request",
                "Cannot specify both cursor and page",
            ));
        }
        if request.page == Some(0) {
            return Err(ApiError::new("invalid_request", "Page must be at least 1"));
        }
        if request
            .query
            .as_ref()
            .is_some_and(|query| query.len() > 256)
            || request.cwd.as_ref().is_some_and(|cwd| cwd.len() > 4096)
        {
            return Err(ApiError::new(
                "invalid_request",
                "The search term or working directory is too long",
            ));
        }
        request.query = request
            .query
            .map(|query| query.trim().to_owned())
            .filter(|query| !query.is_empty());
        self.run(move |connection| {
            if let Some(cwd) = &mut request.cwd {
                if !Path::new(cwd).is_absolute() {
                    return Err(ApiError::new(
                        "invalid_workspace",
                        "The working directory filter requires an absolute path",
                    ));
                }
                if let Ok(path) = std::fs::canonicalize(&cwd) {
                    *cwd = path.to_string_lossy().into_owned();
                }
            }
            let transaction = connection.transaction().map_err(failure)?;
            let current = max_row(&transaction)?;
            let (snapshot, before) = if let Some(cursor) = request.cursor {
                let (snapshot, before) = cursor.split_once(':').ok_or_else(cursor_error)?;
                let snapshot = snapshot.parse::<i64>().map_err(|_| cursor_error())?;
                let before = before.parse::<i64>().map_err(|_| cursor_error())?;
                if snapshot < 0
                    || snapshot > current
                    || before <= 0
                    || before > snapshot.saturating_add(1)
                {
                    return Err(cursor_error());
                }
                (snapshot, before)
            } else {
                (current, current.saturating_add(1))
            };
            let cli = request
                .cli_id
                .map(|id| serde_json::to_string(&id))
                .transpose()
                .map_err(failure)?;
            let agent = request.agent_id.map(|id| id.0);
            let (sql, seventh, eighth) = match request.page {
                Some(page) => (
                    SESSION_PAGE_QUERY,
                    limit as i64 + 1,
                    i64::from(page - 1).saturating_mul(limit as i64),
                ),
                None => (SESSION_QUERY, before, limit as i64 + 1),
            };
            let total: i64 = transaction
                .query_row(
                    SESSION_COUNT_QUERY,
                    params![
                        snapshot,
                        None::<String>,
                        cli,
                        request.cwd,
                        request.query,
                        agent,
                        None::<i64>,
                        None::<i64>,
                        kind.as_str()
                    ],
                    |row| row.get(0),
                )
                .map_err(failure)?;
            let mut statement = transaction.prepare(sql).map_err(failure)?;
            let rows = statement
                .query_map(
                    params![
                        snapshot,
                        None::<String>,
                        cli,
                        request.cwd,
                        request.query,
                        agent,
                        seventh,
                        eighth,
                        kind.as_str()
                    ],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
                )
                .map_err(failure)?;
            let mut sessions = Vec::new();
            let mut last_row = 0;
            let mut next_cursor = None;
            for row in rows {
                let (data, position) = row.map_err(failure)?;
                if sessions.len() == limit {
                    next_cursor = Some(format!("{snapshot}:{last_row}"));
                    break;
                }
                sessions.push(summary(&data)?);
                last_row = position;
            }
            Ok(SessionList {
                sessions,
                next_cursor,
                total: Some(u32::try_from(total).unwrap_or(u32::MAX)),
            })
        })
        .await
    }

    pub async fn session(
        &self,
        request: GetSessionRequest,
        kind: TaskKind,
    ) -> Result<SessionDetail, ApiError> {
        let limit = limit(request.limit)?;
        validate_session_id(&request.session_id)?;
        self.run(move |connection| {
            let transaction = connection.transaction().map_err(failure)?;
            let snapshot = max_row(&transaction)?;
            let kind = kind.as_str();
            let data: Option<String> = transaction
                .query_row(
                    SESSION_QUERY,
                    params![
                        snapshot,
                        request.session_id,
                        None::<String>,
                        None::<String>,
                        None::<String>,
                        None::<String>,
                        snapshot.saturating_add(1),
                        1,
                        kind
                    ],
                    |row| row.get(0),
                )
                .optional()
                .map_err(failure)?;
            let session = summary(
                &data.ok_or_else(|| ApiError::new("session_not_found", "Session not found"))?,
            )?;
            let after = if let Some(cursor) = request.cursor {
                let position = cursor.parse::<i64>().map_err(|_| cursor_error())?;
                let exists: bool = transaction
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM tasks WHERE rowid = ?1
                     AND json_extract(data, '$.session_id') = ?2
                     AND COALESCE(json_extract(data, '$.kind'), 'standard') = ?3)",
                        params![position, request.session_id, kind],
                        |row| row.get(0),
                    )
                    .map_err(failure)?;
                if position <= 0 || !exists {
                    return Err(cursor_error());
                }
                position
            } else {
                0
            };
            let mut statement = transaction
                .prepare(
                    "
SELECT json_object(
  'id', id,
  'parent_task_id', json_extract(data, '$.parent_task_id'),
  'agent_id', json_extract(data, '$.agent_id'),
  'agent_name', json_extract(data, '$.agent_name'),
  'agent_fallback_reason', json_extract(data, '$.agent_fallback_reason'),
  'permission', json_extract(data, '$.permission'),
  'prompt_preview', substr(json_extract(data, '$.prompt'), 1, 1024),
  'output_preview', substr(json_extract(data, '$.output'), 1, 1024),
  'state', json_extract(data, '$.state'),
  'created_at', json_extract(data, '$.created_at'),
  'updated_at', json_extract(data, '$.updated_at')
), rowid
FROM tasks WHERE json_extract(data, '$.session_id') = ?1 AND rowid > ?2
  AND COALESCE(json_extract(data, '$.kind'), 'standard') = ?4
ORDER BY rowid LIMIT ?3",
                )
                .map_err(failure)?;
            let rows = statement
                .query_map(
                    params![request.session_id, after, limit as u32 + 1, kind],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
                )
                .map_err(failure)?;
            let mut tasks = Vec::new();
            let mut last_row = after;
            let mut next_cursor = None;
            for row in rows {
                let (data, position) = row.map_err(failure)?;
                if tasks.len() == limit {
                    next_cursor = Some(last_row.to_string());
                    break;
                }
                let mut task: SessionTaskSummary = serde_json::from_str(&data).map_err(failure)?;
                task.prompt_preview = preview(&task.prompt_preview, 160);
                task.output_preview = preview(&task.output_preview, 256);
                tasks.push(task);
                last_row = position;
            }
            Ok(SessionDetail {
                session,
                tasks,
                next_cursor,
            })
        })
        .await
    }
}
