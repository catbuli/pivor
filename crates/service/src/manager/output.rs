use super::TaskManager;
use pivor_core::{ApiError, CliId, MAX_LOG_BYTES, MAX_OUTPUT_BYTES, TaskQuery, TaskRecord};
use std::{io::ErrorKind, path::PathBuf};
use tokio::io::AsyncReadExt;

impl TaskManager {
    pub async fn task_view(&self, id: &str, query: TaskQuery) -> Result<TaskRecord, ApiError> {
        let mut record = self.task(id).await?;
        if record.cli_id == CliId::Zcode
            && record.state.is_terminal()
            && (record.resolved_model.is_none() || record.resolved_reasoning_effort.is_none())
            && uuid::Uuid::parse_str(&record.id).is_ok()
            && let Some(settings) =
                crate::adapters::zcode_logged_settings(&self.log_path(&record.id)).await
            && (record.resolved_model.is_none() || record.resolved_model == settings.model)
        {
            record.resolved_model = record.resolved_model.or(settings.model);
            record.resolved_reasoning_effort = record
                .resolved_reasoning_effort
                .or(settings.reasoning_effort);
        }
        if let Some(sequence) = query.after_sequence {
            record.events.retain(|event| event.sequence > sequence);
        }
        if query.offset.is_none() && query.limit.is_none() {
            return Ok(record);
        }

        let limit = query.limit.map_or(MAX_OUTPUT_BYTES, |limit| limit as usize);
        if !(1..=MAX_OUTPUT_BYTES).contains(&limit) {
            return Err(ApiError::new(
                "invalid_request",
                format!("The output page limit must be between 1 and {MAX_OUTPUT_BYTES} bytes"),
            ));
        }
        let full_output = if record.state.is_terminal() && uuid::Uuid::parse_str(&record.id).is_ok()
        {
            self.read_task_output(&record.id).await?
        } else {
            None
        };
        let output = full_output.as_deref().unwrap_or(&record.output);
        let total = output.len();
        record.output_storage_shortfall = record
            .output_total_bytes
            .map(|stored| stored > total as u64)
            .or_else(|| (record.output_source_truncated.is_some() && total == 0).then_some(false));
        let start = output.ceil_char_boundary(query.offset.unwrap_or(0).min(total as u64) as usize);
        let mut end = output.floor_char_boundary(start + limit);
        if end == start && start < total {
            end = output.ceil_char_boundary(start + 1);
        }
        record.output = output[start..end].to_owned();
        record.output_offset = Some(start as u64);
        record.output_total_bytes = Some(total as u64);
        record.output_next_offset = (end < total).then_some(end as u64);
        record.output_truncated = record.output_next_offset.is_some();
        Ok(record)
    }

    pub(super) fn log_path(&self, id: &str) -> PathBuf {
        self.0.data_dir.join("logs").join(format!("{id}.jsonl"))
    }

    fn output_path(&self, id: &str) -> PathBuf {
        self.0
            .data_dir
            .join("logs")
            .join(format!("{id}.output.txt"))
    }

    async fn read_task_output(&self, id: &str) -> Result<Option<String>, ApiError> {
        let path = self.output_path(id);
        match tokio::fs::symlink_metadata(&path).await {
            Ok(metadata) if metadata.is_file() => {}
            Ok(_) => return Ok(None),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(crate::internal(error)),
        }
        let file = match tokio::fs::File::open(path).await {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(crate::internal(error)),
        };
        let mut output = String::new();
        file.take(MAX_LOG_BYTES as u64 + 1)
            .read_to_string(&mut output)
            .await
            .map_err(crate::internal)?;
        if output.len() > MAX_LOG_BYTES {
            return Err(crate::internal(
                "Task output file exceeds the storage limit",
            ));
        }
        Ok(Some(output))
    }

    pub(super) async fn save_task_output(
        &self,
        record: &mut TaskRecord,
        output: String,
    ) -> Result<(), ApiError> {
        let full_len = output.len();
        let bounded_len = output.floor_char_boundary(MAX_OUTPUT_BYTES);
        record.output = output[..bounded_len].to_owned();
        if full_len == 0 {
            return Ok(());
        }

        let path = self.output_path(&record.id);
        let directory = self.0.data_dir.join("logs");
        crate::service_log::spawn_blocking(move || {
            let file = crate::files::stage_file(&directory, output.as_bytes())?;
            file.persist_noclobber(path).map_err(|error| error.error)?;
            Ok::<_, std::io::Error>(())
        })
        .await
        .map_err(crate::internal)?
        .map_err(crate::internal)?;
        record.output_offset = Some(0);
        record.output_total_bytes = Some(full_len as u64);
        record.output_next_offset = (full_len > bounded_len).then_some(bounded_len as u64);
        record.output_truncated |= full_len > bounded_len;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
