use super::*;
use crate::{
    adapters::ParsedOutput, manager::execution::read_lines, service_log::ServiceLog, storage::Store,
};
use pivor_core::{CleanupHistoryRequest, CliId};
use std::sync::Arc;

use crate::mcp::{Backend, PivorMcp, tools_match_contract};
use rmcp::{ServiceExt, model::CallToolRequestParams};

struct BrokenOutput(&'static [u8]);

impl tokio::io::AsyncRead for BrokenOutput {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
        buffer: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        if self.0.is_empty() {
            return std::task::Poll::Ready(Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionReset,
                "fixture pipe read failed",
            )));
        }
        let count = self.0.len().min(buffer.remaining());
        buffer.put_slice(&self.0[..count]);
        self.0 = &self.0[count..];
        std::task::Poll::Ready(Ok(()))
    }
}

#[tokio::test]
async fn output_read_errors_are_reported_even_after_a_completion_event() {
    for stderr in [false, true] {
        let (sender, mut receiver) = tokio::sync::mpsc::channel(2);
        read_lines(
            BrokenOutput(b"{\"type\":\"turn.completed\"}\n"),
            sender,
            stderr,
        )
        .await;
        assert!(receiver.recv().await.unwrap().is_ok());
        let error = receiver.recv().await.unwrap().unwrap_err();
        assert_eq!(error.code, "cli_output_error");
        assert!(
            error
                .message
                .contains(if stderr { "stderr" } else { "stdout" })
        );
        assert!(error.message.contains("fixture pipe read failed"));
        assert!(receiver.recv().await.is_none());
    }
}

#[tokio::test]
async fn invalid_stdout_is_rejected_while_stderr_remains_a_bounded_diagnostic() {
    for newline in [false, true] {
        let mut input = vec![b'x'; 2 * MAX_LOG_BYTES + 1];
        if newline {
            input.push(b'\n');
        }
        for stderr in [false, true] {
            let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
            read_lines(input.as_slice(), sender, stderr).await;
            let event = receiver.recv().await.unwrap();
            if stderr {
                let (stream, text, truncated) = event.unwrap();
                assert!(stream && truncated);
                assert_eq!(text.len(), MAX_OUTPUT_BYTES);
            } else {
                let error = event.unwrap_err();
                assert_eq!(error.code, "cli_output_error");
                assert!(error.message.contains("stdout line exceeds"));
            }
        }
    }
    let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
    read_lines(&b"\xff\n"[..], sender, false).await;
    assert!(
        receiver
            .recv()
            .await
            .unwrap()
            .unwrap_err()
            .message
            .contains("invalid UTF-8")
    );
}

#[tokio::test]
async fn stored_output_preserves_long_protocol_lines_and_utf8_page_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().join("logs");
    std::fs::create_dir(&logs).unwrap();
    let manager = TaskManager::new(
        Store::open(&dir.path().join("pivor.sqlite3"))
            .await
            .unwrap(),
        dir.path().to_owned(),
        Arc::new(ServiceLog::new(dir.path().to_path_buf())),
        pivor_core::ServiceOrigin::Cli,
    );
    let answer = "€✓🙂\n".repeat(16_000);
    let line = serde_json::to_vec(&serde_json::json!({
        "type": "item.completed",
        "item": {"type": "agent_message", "text": answer}
    }))
    .unwrap();
    let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
    read_lines(line.as_slice(), sender, false).await;
    let (_, line, truncated) = receiver.recv().await.unwrap().unwrap();
    assert!(!truncated);
    let mut parsed = ParsedOutput::default();
    parsed.ingest(CliId::Codex, &line);
    assert_eq!(parsed.answer, answer);

    let id = uuid::Uuid::new_v4().to_string();
    let mut record: TaskRecord = serde_json::from_value(serde_json::json!({
        "id": id, "session_id": id, "cli_id": "codex", "cwd": "/workspace",
        "prompt": "test", "state": "succeeded", "created_at": "2025-01-01T00:00:00Z",
        "updated_at": "2025-01-01T00:00:00Z", "output": "", "output_truncated": false,
        "events": [{"sequence": 1, "kind": "event", "text": "first"},
                   {"sequence": 2, "kind": "event", "text": "second"}]
    }))
    .unwrap();
    record.finished_at = Some(record.updated_at.clone());
    manager
        .save_task_output(&mut record, parsed.answer)
        .await
        .unwrap();
    let preview_len = answer.floor_char_boundary(MAX_OUTPUT_BYTES);
    assert_eq!(record.output, answer[..preview_len]);
    assert_eq!(record.output_next_offset, Some(preview_len as u64));
    assert!(record.output_truncated);
    manager
        .0
        .store
        .insert(record.clone(), None, "{}".into())
        .await
        .unwrap();

    let mut combined = record.output;
    let mut offset = record.output_next_offset;
    while let Some(start) = offset {
        let page = manager
            .task_view(
                &id,
                TaskQuery {
                    after_sequence: Some(1),
                    offset: Some(start),
                    limit: None,
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(page.output_offset, Some(start));
        assert_eq!(page.output_total_bytes, Some(answer.len() as u64));
        assert_eq!(page.events.len(), 1);
        assert_eq!(page.events[0].sequence, 2);
        combined.push_str(&page.output);
        assert_eq!(
            page.output_next_offset,
            (combined.len() < answer.len()).then_some(combined.len() as u64)
        );
        offset = page.output_next_offset;
    }
    assert_eq!(combined, answer);
    let (server_io, client_io) = tokio::io::duplex(4096);
    let server = PivorMcp::new(Backend::Local(manager.clone()));
    let (server, client) = tokio::join!(server.serve(server_io), ().serve(client_io));
    let server = server.unwrap();
    let client = client.unwrap();
    let tools = client.list_tools(Default::default()).await.unwrap();
    assert!(tools_match_contract(&tools.tools));
    let status = client
        .call_tool(
            CallToolRequestParams::new("task_status").with_arguments(
                serde_json::json!({"task_id": id, "after_sequence": 1})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap();
    assert_eq!(
        status.structured_content.unwrap()["events"][0]["sequence"],
        2
    );
    let page = client
        .call_tool(
            CallToolRequestParams::new("task_result").with_arguments(
                serde_json::json!({"task_id": id, "offset": 1, "limit": 1})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap();
    let page: TaskRecord = serde_json::from_value(page.structured_content.unwrap()).unwrap();
    assert_eq!(page.output, "✓");
    assert_eq!(page.output_offset, Some(3));
    assert_eq!(page.output_next_offset, Some(6));
    client.cancel().await.unwrap();
    server.cancel().await.unwrap();

    assert_eq!(
        manager.history_usage().await.unwrap().log_bytes,
        answer.len() as u64
    );
    let cleanup = manager
        .cleanup_history(CleanupHistoryRequest {
            before: crate::now(),
        })
        .await
        .unwrap();
    assert_eq!(cleanup.removed_logs, 1);
    assert!(!manager.output_path(&id).exists());
}
