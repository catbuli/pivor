use super::*;

#[tokio::test]
async fn cleanup_reports_deleted_records_when_log_scan_fails() {
    let harness = Harness::new().await;
    let task = harness
        .client
        .start(&harness.request("finished"))
        .await
        .unwrap();
    harness.finished(&task.id).await;
    let preview = wait_for_cleanup_preview(&harness.client, 1).await;
    assert!(preview.log_count > 0);
    let logs = harness.dir.path().join("data/logs");
    let moved_logs = logs.with_file_name("moved-logs");
    std::fs::rename(&logs, &moved_logs).unwrap();

    let result = harness
        .client
        .cleanup_history(&CleanupHistoryRequest {
            before: preview.before,
        })
        .await
        .unwrap();
    assert_eq!(result.removed_sessions, 1);
    assert_eq!(result.removed_tasks, 1);
    assert_eq!(result.removed_logs, 0);
    assert!(result.log_scan_failed);
    assert_eq!(
        harness.client.task(&task.id).await.unwrap_err().code,
        "task_not_found"
    );

    std::fs::rename(&moved_logs, &logs).unwrap();
    let preview = wait_for_cleanup_preview(&harness.client, 0).await;
    let retry = harness
        .client
        .cleanup_history(&CleanupHistoryRequest {
            before: preview.before,
        })
        .await
        .unwrap();
    assert_eq!(retry.removed_tasks, 0);
    assert_eq!(retry.removed_logs, preview.log_count);
    assert!(retry.removed_logs > 0);
    assert!(!retry.log_scan_failed);
    harness.close().await;
}

#[tokio::test]
async fn history_cleanup_rechecks_active_sessions_and_preserves_native_files() {
    let harness = Harness::new().await;
    let mut request = harness.request("remember:keep native context");
    request.idempotency_key = Some("cleaned-key".into());
    let first = harness.client.start(&request).await.unwrap();
    let first = harness.finished(&first.id).await;
    let first_output = harness
        .dir
        .path()
        .join(format!("data/logs/{}.output.txt", first.id));
    assert_eq!(
        std::fs::read_to_string(&first_output).unwrap(),
        first.output
    );
    let native_before = std::fs::read_dir(&harness.workspace).unwrap().count();
    let preview = wait_for_cleanup_preview(&harness.client, 1).await;
    assert_eq!(preview.task_count, 1);
    assert_eq!(preview.log_count, 2);
    let continued = harness
        .client
        .resume(&harness.continuation(&first.id, "sleep"))
        .await
        .unwrap();
    wait_until_running(&harness.client, &continued.id).await;
    let result = harness
        .client
        .cleanup_history(&CleanupHistoryRequest {
            before: preview.before,
        })
        .await
        .unwrap();
    assert_eq!(result.removed_tasks, 0);
    assert_eq!(result.removed_logs, 0);
    assert!(first_output.is_file());
    assert_eq!(harness.client.task(&first.id).await.unwrap().id, first.id);
    harness.client.cancel(&continued.id).await.unwrap();
    harness.finished(&continued.id).await;
    let logs = harness.dir.path().join("data/logs");
    let orphans = ["jsonl", "output.txt"].map(|suffix| {
        let path = logs.join(format!("{}.{suffix}", uuid::Uuid::new_v4()));
        std::fs::write(&path, "orphan log").unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000))
            .unwrap();
        path
    });
    let unrelated = logs.join("keep.txt");
    std::fs::write(&unrelated, "keep").unwrap();
    let preview = wait_for_cleanup_preview(&harness.client, 2).await;
    assert_eq!(preview.task_count, 2);
    assert_eq!(preview.session_count, 1);
    assert_eq!(preview.log_count, 5);
    assert_eq!(
        harness.client.history_usage().await.unwrap().log_bytes,
        preview.log_bytes
    );
    let result = harness
        .client
        .cleanup_history(&CleanupHistoryRequest {
            before: preview.before,
        })
        .await
        .unwrap();
    assert_eq!(result.removed_tasks, 2);
    assert_eq!(result.removed_logs, 5);
    assert_eq!(result.freed_log_bytes, preview.log_bytes);
    assert!(result.database_compacted);
    assert_eq!(result.failed_logs, 0);
    assert!(!first_output.exists());
    assert!(orphans.iter().all(|path| !path.exists()));
    assert!(unrelated.exists());
    assert!(std::fs::read_dir(&harness.workspace).unwrap().count() >= native_before);
    assert_eq!(
        harness.client.start(&request).await.unwrap_err().code,
        "task_history_removed"
    );
    assert_eq!(
        harness.client.task(&first.id).await.unwrap_err().code,
        "task_not_found"
    );
    let usage = harness.client.history_usage().await.unwrap();
    assert_eq!(usage.task_count, 0);
    assert_eq!(usage.session_count, 0);
    assert_eq!(usage.log_bytes, 0);
    assert!(usage.database_bytes > 0);
    assert_eq!(
        harness
            .client
            .preview_history_cleanup(&PreviewHistoryCleanupRequest {
                older_than_days: 3651
            })
            .await
            .unwrap_err()
            .code,
        "invalid_request"
    );
    assert_eq!(
        harness
            .client
            .cleanup_history(&CleanupHistoryRequest {
                before: "2099-01-01T00:00:00.000Z".into()
            })
            .await
            .unwrap_err()
            .code,
        "invalid_request"
    );
    harness.close().await;
}

#[tokio::test]
async fn saved_retention_policy_cleans_old_sessions_after_restart() {
    let harness = Harness::new().await;
    let first = harness
        .client
        .start(&harness.request("remember:retention context"))
        .await
        .unwrap();
    harness.finished(&first.id).await;
    let mut settings = harness.client.settings().await.unwrap();
    settings.history_retention_days = Some(0);
    assert_eq!(
        harness
            .client
            .save_settings(&settings)
            .await
            .unwrap_err()
            .code,
        "invalid_settings"
    );
    settings.history_retention_days = Some(30);
    harness.client.save_settings(&settings).await.unwrap();
    harness.client.shutdown().await.unwrap();
    harness.server.await.unwrap().unwrap();
    let data = harness.dir.path().join("data");
    let connection = rusqlite::Connection::open(data.join("pivor.sqlite3")).unwrap();
    connection.execute("UPDATE tasks SET data=json_set(data,'$.updated_at','2020-01-01T00:00:00.000Z','$.finished_at','2020-01-01T00:00:00.000Z')", []).unwrap();
    drop(connection);
    let server = tokio::spawn(pivor_service::serve(data.clone()));
    let client = connect(&data).await;
    tokio::time::timeout(Duration::from_secs(4), async {
        while client.history_usage().await.unwrap().task_count != 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        client.settings().await.unwrap().history_retention_days,
        Some(30)
    );
    client.shutdown().await.unwrap();
    server.await.unwrap().unwrap();
}
