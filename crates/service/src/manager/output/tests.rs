use super::*;
use crate::{service_log::ServiceLog, storage::Store};
use pivor_core::CleanupHistoryRequest;
use std::sync::Arc;

use crate::mcp::{Backend, PivorMcp, tools_match_contract};
use rmcp::{ServiceExt, model::CallToolRequestParams};

#[tokio::test]
async fn stored_output_preserves_utf8_page_boundaries() {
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
        .save_task_output(&mut record, answer.clone())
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
