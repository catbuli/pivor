use super::TaskManager;
use pivor_core::{
    ApiError, CliId, MAX_LOG_BYTES, MAX_OUTPUT_BYTES, TaskKind, TaskQuery, TaskRecord,
};
use std::{io::ErrorKind, ops::Range, path::PathBuf};
use tokio::io::{AsyncReadExt, AsyncSeekExt, SeekFrom};

const OUTPUT_OMISSION: &str = "\n[… output omitted …]\n";

pub(super) struct HandoffOutput {
    pub text: String,
    pub clipped: bool,
}

fn output_split(limit: usize) -> (usize, usize) {
    let available = limit.saturating_sub(OUTPUT_OMISSION.len());
    (available / 4, available - available / 4)
}

pub(super) fn clip_handoff_output(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    if limit <= OUTPUT_OMISSION.len() {
        return String::new();
    }
    let (head, tail) = output_split(limit);
    format!(
        "{}{OUTPUT_OMISSION}{}",
        &text[..text.floor_char_boundary(head)],
        &text[text.ceil_char_boundary(text.len() - tail)..]
    )
}

async fn output_window(
    file: &mut tokio::fs::File,
    range: Range<u64>,
    trim_start: bool,
    trim_end: bool,
) -> Option<String> {
    file.seek(SeekFrom::Start(range.start)).await.ok()?;
    let mut bytes = vec![0; (range.end - range.start) as usize];
    file.read_exact(&mut bytes).await.ok()?;
    let start = if trim_start {
        bytes
            .iter()
            .take_while(|byte| **byte & 0xc0 == 0x80)
            .count()
    } else {
        0
    };
    if start > 3 {
        return None;
    }
    let bytes = &bytes[start..];
    let end = match std::str::from_utf8(bytes) {
        Ok(_) => bytes.len(),
        Err(error) if trim_end && error.error_len().is_none() => error.valid_up_to(),
        Err(_) => return None,
    };
    String::from_utf8(bytes[..end].to_vec()).ok()
}

impl TaskManager {
    pub async fn task_view(
        &self,
        id: &str,
        query: TaskQuery,
        kind: Option<TaskKind>,
    ) -> Result<TaskRecord, ApiError> {
        let mut record = self.task_of_kind(id, kind).await?;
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

    pub(super) async fn read_handoff_output(
        &self,
        task: &TaskRecord,
        limit: usize,
    ) -> Option<HandoffOutput> {
        uuid::Uuid::parse_str(&task.id).ok()?;
        let path = self.output_path(&task.id);
        if !tokio::fs::symlink_metadata(&path).await.ok()?.is_file() {
            return None;
        }
        let mut file = tokio::fs::File::open(path).await.ok()?;
        let metadata = file.metadata().await.ok()?;
        let total = metadata.len();
        if !metadata.is_file()
            || total > MAX_LOG_BYTES as u64
            || task
                .output_total_bytes
                .is_some_and(|expected| expected != total)
            || total <= task.output.len() as u64
        {
            return None;
        }
        let prefix = task.output.floor_char_boundary(64);
        if output_window(&mut file, 0..prefix as u64, false, false).await? != task.output[..prefix]
        {
            return None;
        }
        let (start, end) = task.answer_span.map_or((0, total), |span| {
            (u64::from(span.start), u64::from(span.end))
        });
        if start >= end || end > total {
            return None;
        }
        if end - start <= limit as u64 {
            return Some(HandoffOutput {
                text: output_window(&mut file, start..end, false, false).await?,
                clipped: false,
            });
        }
        let (head, tail) = output_split(limit);
        let head = output_window(&mut file, start..start + head as u64, false, true).await?;
        let tail = output_window(&mut file, end - tail as u64..end, true, false).await?;
        Some(HandoffOutput {
            text: format!("{head}{OUTPUT_OMISSION}{tail}"),
            clipped: true,
        })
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
