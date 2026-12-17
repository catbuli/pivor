use super::TaskManager;
use chrono::{DateTime, SecondsFormat, Utc};
use pivor_core::*;
use std::{
    collections::HashSet,
    io::ErrorKind,
    path::{Path, PathBuf},
};

struct TaskFile {
    id: String,
    path: PathBuf,
    bytes: u64,
    modified: DateTime<Utc>,
}

impl TaskFile {
    fn eligible(
        &self,
        selected: &HashSet<String>,
        retained: &HashSet<String>,
        before: DateTime<Utc>,
    ) -> bool {
        selected.contains(&self.id) || (!retained.contains(&self.id) && self.modified < before)
    }
}

fn cutoff(days: u32) -> Result<String, ApiError> {
    if days > 3650 {
        return Err(ApiError::new(
            "invalid_request",
            "The cleanup window must be 0 to 3650 days. Use 0 to include all finished sessions",
        ));
    }
    Ok((Utc::now() - chrono::Duration::days(days.into()))
        .to_rfc3339_opts(SecondsFormat::Millis, true))
}

fn validate_before(before: &str) -> Result<DateTime<Utc>, ApiError> {
    let before = DateTime::parse_from_rfc3339(before)
        .map_err(|_| ApiError::new("invalid_request", "Invalid cleanup cutoff. Preview again"))?
        .with_timezone(&Utc);
    if before > Utc::now() {
        return Err(ApiError::new(
            "invalid_request",
            "The cleanup cutoff cannot be in the future",
        ));
    }
    Ok(before)
}

impl TaskManager {
    async fn protected_history(&self) -> Vec<String> {
        let active: Vec<_> = self.0.active.lock().await.values().cloned().collect();
        let mut protected = HashSet::new();
        for entry in active {
            let task = entry.record.lock().await;
            protected.insert(task.id.clone());
            if let Some(id) = task
                .handoff
                .as_ref()
                .and_then(|handoff| handoff.summary_task_id.as_ref())
            {
                protected.insert(id.clone());
            }
        }
        protected.into_iter().collect()
    }

    async fn task_files(dir: &Path, suffixes: &[&str]) -> Result<Vec<TaskFile>, ApiError> {
        let mut entries = tokio::fs::read_dir(dir).await.map_err(crate::internal)?;
        let mut files = Vec::new();
        while let Some(entry) = entries.next_entry().await.map_err(crate::internal)? {
            if !entry.file_type().await.map_err(crate::internal)?.is_file() {
                continue;
            }
            let name = entry.file_name();
            let Some(id) = name
                .to_str()
                .and_then(|name| suffixes.iter().find_map(|suffix| name.strip_suffix(suffix)))
            else {
                continue;
            };
            if uuid::Uuid::parse_str(id).is_err() {
                continue;
            }
            let metadata = match entry.metadata().await {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(error) => return Err(crate::internal(error)),
            };
            files.push(TaskFile {
                id: id.into(),
                path: entry.path(),
                bytes: metadata.len(),
                modified: metadata.modified().map_err(crate::internal)?.into(),
            });
        }
        Ok(files)
    }

    async fn task_logs(&self) -> Result<Vec<TaskFile>, ApiError> {
        Self::task_files(&self.0.data_dir.join("logs"), &[".jsonl", ".output.txt"]).await
    }

    async fn cleanup_logs(
        &self,
        selected: &HashSet<String>,
        before: DateTime<Utc>,
    ) -> Result<Vec<TaskFile>, ApiError> {
        let retained = self.0.store.task_ids().await?;
        Ok(self
            .task_logs()
            .await?
            .into_iter()
            .filter(|log| log.eligible(selected, &retained, before))
            .collect())
    }

    async fn cleanup_markers(
        &self,
        selected: &HashSet<String>,
        before: DateTime<Utc>,
    ) -> Result<(), ApiError> {
        let dir = crate::ipc::ipc_dir(&self.0.data_dir);
        let legacy = self.0.data_dir.join("ipc");
        let mut directories = vec![dir];
        if legacy != directories[0] {
            directories.push(legacy);
        }
        let retained = self.0.store.task_ids().await?;
        for dir in directories {
            match tokio::fs::symlink_metadata(&dir).await {
                Ok(metadata) if metadata.is_dir() => {}
                Ok(_) => continue,
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(error) => return Err(crate::internal(error)),
            }
            for file in Self::task_files(&dir, &[".done"]).await? {
                if file.eligible(selected, &retained, before)
                    && let Err(error) = tokio::fs::remove_file(&file.path).await
                    && error.kind() != ErrorKind::NotFound
                {
                    crate::service_log::record(
                        ServiceLogLevel::Warn,
                        "service/history",
                        "Could not delete the task completion marker",
                        Some(crate::service_log::io_detail(&error)),
                    );
                }
            }
        }
        Ok(())
    }

    pub async fn history_usage(&self) -> Result<HistoryUsage, ApiError> {
        let (task_count, session_count) = self.0.store.history_counts().await?;
        let mut database_bytes = 0;
        for name in ["pivor.sqlite3", "pivor.sqlite3-wal", "pivor.sqlite3-shm"] {
            match tokio::fs::symlink_metadata(self.0.data_dir.join(name)).await {
                Ok(metadata) if metadata.is_file() => database_bytes += metadata.len(),
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(crate::internal(error)),
            }
        }
        Ok(HistoryUsage {
            task_count,
            session_count,
            database_bytes,
            log_bytes: self.task_logs().await?.iter().map(|log| log.bytes).sum(),
        })
    }

    pub async fn preview_history_cleanup(
        &self,
        request: PreviewHistoryCleanupRequest,
    ) -> Result<HistoryCleanupPreview, ApiError> {
        let _guard = self.0.starts.lock().await;
        let before = cutoff(request.older_than_days)?;
        let selected = self
            .0
            .store
            .history_candidates(before.clone(), self.protected_history().await)
            .await?;
        let logs = self
            .cleanup_logs(&selected.task_ids, validate_before(&before)?)
            .await?;
        Ok(HistoryCleanupPreview {
            before,
            task_count: selected.task_ids.len() as u32,
            session_count: selected.session_count,
            skipped_worktree_sessions: selected.skipped_worktree_sessions,
            log_count: logs.len() as u32,
            log_bytes: logs.iter().map(|log| log.bytes).sum(),
        })
    }

    pub async fn cleanup_history(
        &self,
        request: CleanupHistoryRequest,
    ) -> Result<HistoryCleanupResult, ApiError> {
        self.cleanup_history_for(request, "Manual task history cleanup complete", true)
            .await
            .inspect_err(|error| {
                crate::log_operation_failure(
                    "service/history",
                    "Manual task history cleanup failed",
                    error,
                );
            })
    }

    async fn cleanup_history_for(
        &self,
        request: CleanupHistoryRequest,
        message: &'static str,
        remove_unconfirmed: bool,
    ) -> Result<HistoryCleanupResult, ApiError> {
        let _guard = self.0.starts.lock().await;
        let before = validate_before(&request.before)?;
        let mut protected = self.protected_history().await;
        if !remove_unconfirmed {
            protected.extend(
                self.0
                    .store
                    .unconfirmed_deepseek_tasks()
                    .await?
                    .into_iter()
                    .map(|task| task.id),
            );
        }
        let (selected, database_compacted) = self
            .0
            .store
            .cleanup_history(
                before.to_rfc3339_opts(SecondsFormat::Millis, true),
                protected,
            )
            .await?;
        if !selected.task_ids.is_empty() {
            self.0
                .scheduler
                .lock()
                .await
                .release_removed_history(&selected.task_ids);
            self.0.schedule_changed.notify_waiters();
        }
        if let Err(error) = self.cleanup_markers(&selected.task_ids, before).await {
            crate::log_operation_failure(
                "service/history",
                "Could not clean up task completion markers",
                &error,
            );
        }
        let mut result = HistoryCleanupResult {
            removed_tasks: selected.task_ids.len() as u32,
            removed_sessions: selected.session_count,
            skipped_worktree_sessions: selected.skipped_worktree_sessions,
            database_compacted,
            ..Default::default()
        };
        let logs = match self.cleanup_logs(&selected.task_ids, before).await {
            Ok(logs) => logs,
            Err(error) => {
                result.log_scan_failed = true;
                crate::log_operation_failure(
                    "service/history",
                    "Could not scan task logs for cleanup",
                    &error,
                );
                Vec::new()
            }
        };
        for log in logs {
            match tokio::fs::remove_file(&log.path).await {
                Ok(()) => {
                    result.removed_logs += 1;
                    result.freed_log_bytes += log.bytes;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    result.failed_logs += 1;
                    crate::service_log::record(
                        ServiceLogLevel::Warn,
                        "service/history",
                        "Could not delete the task log",
                        Some(crate::service_log::io_detail(&error)),
                    );
                }
            }
        }
        crate::service_log::record(
            ServiceLogLevel::Info,
            "service/history",
            message,
            Some(format!(
                "Removed {} tasks, {} sessions, and {} task logs. Skipped {} sessions with worktrees. Failed to remove {} logs",
                result.removed_tasks,
                result.removed_sessions,
                result.removed_logs,
                result.skipped_worktree_sessions,
                result.failed_logs
            )),
        );
        Ok(result)
    }

    pub async fn cleanup_retained_history(&self) -> Result<(), ApiError> {
        if let Some(days) = self.settings().await?.history_retention_days {
            self.cleanup_history_for(
                CleanupHistoryRequest {
                    before: cutoff(days)?,
                },
                "Scheduled task history cleanup complete",
                false,
            )
            .await?;
        }
        Ok(())
    }
}
