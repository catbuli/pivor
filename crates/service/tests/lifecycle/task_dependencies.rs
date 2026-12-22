use super::*;

fn prerequisite_id(target: &TaskRecord) -> &str {
    target
        .handoff
        .as_ref()
        .unwrap()
        .summary_task_id
        .as_deref()
        .unwrap()
}

fn release(cwd: &std::path::Path, task_id: &str) {
    std::fs::write(cwd.join(format!("fixture-release-{task_id}")), "").unwrap();
}

fn database(harness: &Harness) -> rusqlite::Connection {
    let connection =
        rusqlite::Connection::open(harness.dir.path().join("data/pivor.sqlite3")).unwrap();
    connection.busy_timeout(Duration::from_secs(2)).unwrap();
    connection
}

async fn assert_blocked(client: &ServiceClient, id: &str) {
    let queued = client.task(id).await.unwrap();
    assert_eq!(queued.state, TaskState::Queued);
    assert_eq!(
        queued.queue_wait_reason,
        Some(QueueWaitReason::ContextSummary)
    );
    assert!(queued.started_at.is_none());
}

async fn single_slot(client: &ServiceClient) {
    let mut settings = client.settings().await.unwrap();
    settings.max_concurrent_tasks = 1;
    client.save_settings(&settings).await.unwrap();
}

#[tokio::test]
async fn one_slot_runs_one_idempotent_group_and_allows_normal_resume() {
    let harness = Harness::with_prerequisite(Some("dependency-gate")).await;
    single_slot(&harness.client).await;
    let source = handoff::start(&harness, "remember:source").await;
    let mut request = handoff::review(&source);
    request.idempotency_key = Some("dependency-group".into());
    let client = &harness.client;
    let (left, right) = tokio::time::timeout(Duration::from_secs(4), async {
        tokio::join!(client.handoff(&request), client.handoff(&request))
    })
    .await
    .unwrap();
    let target = left.unwrap();
    let replay = right.unwrap();
    assert_eq!(target.id, replay.id);
    assert_ne!(target.dispatch_created, replay.dispatch_created);
    assert_eq!(prerequisite_id(&target), prerequisite_id(&replay));
    let prerequisite = prerequisite_id(&target);
    wait_until_running(client, prerequisite).await;
    assert_blocked(client, &target.id).await;
    assert_eq!(client.health().await.unwrap().active_tasks, 2);
    let summaries = client
        .tasks_by_kind(TaskKind::ContextSummary)
        .await
        .unwrap();
    assert_eq!(summaries.len(), 1);
    assert_eq!(
        summaries[0].summary_origin.as_ref().unwrap(),
        &ContextSummaryOrigin {
            source_task_id: source.id.clone(),
            target_task_id: target.id.clone()
        }
    );
    let connection = database(&harness);
    let key: Option<String> = connection
        .query_row(
            "SELECT idempotency_key FROM tasks WHERE id=?1",
            [prerequisite],
            |row| row.get(0),
        )
        .unwrap();
    assert!(key.is_none());
    release(&harness.workspace, prerequisite);
    let finished = harness.finished(&target.id).await;
    assert_eq!(finished.state, TaskState::Succeeded);
    assert_eq!(
        finished.handoff.unwrap().summary_status,
        Some(ContextSummaryStatus::Summarized)
    );
    assert_eq!(
        client.task(prerequisite).await.unwrap().state,
        TaskState::Succeeded
    );
    let process_count: u32 = connection
        .query_row(
            "SELECT count(*) FROM task_processes WHERE task_id=?1",
            [prerequisite],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(process_count, 0);
    let resumed = client
        .resume(&harness.continuation(&target.id, "continue"))
        .await
        .unwrap();
    assert_eq!(
        harness.finished(&resumed.id).await.state,
        TaskState::Succeeded
    );
    assert_eq!(resumed.session_id, target.session_id);
    assert_eq!(resumed.parent_task_id.as_deref(), Some(target.id.as_str()));
    assert_eq!(
        client
            .tasks_by_kind(TaskKind::ContextSummary)
            .await
            .unwrap()
            .len(),
        1
    );
    harness.close().await;
}

#[tokio::test]
async fn concurrent_groups_stay_blocked_and_obey_lowered_capacity() {
    let harness = Harness::with_prerequisite(Some("dependency-gate")).await;
    let client = &harness.client;
    let source = handoff::start(&harness, "source").await;
    let mut settings = client.settings().await.unwrap();
    settings.max_concurrent_tasks = 2;
    settings.allow_concurrent_directory_writes = true;
    let mut settings = client.save_settings(&settings).await.unwrap();
    let request = handoff::review(&source);
    let first = client.handoff(&request).await.unwrap();
    let second = client.handoff(&request).await.unwrap();
    for target in [&first, &second] {
        wait_until_running(client, prerequisite_id(target)).await;
        assert_blocked(client, &target.id).await;
    }
    let third = client.handoff(&request).await.unwrap();
    settings.max_concurrent_tasks = 1;
    client.save_settings(&settings).await.unwrap();
    release(&harness.workspace, prerequisite_id(&first));
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            let task = client.task(&first.id).await.unwrap();
            assert_eq!(task.state, TaskState::Queued);
            if task.queue_wait_reason == Some(QueueWaitReason::Capacity) {
                break;
            }
            assert_eq!(
                task.queue_wait_reason,
                Some(QueueWaitReason::ContextSummary)
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_blocked(client, &second.id).await;
    assert_eq!(
        client
            .task(prerequisite_id(&third))
            .await
            .unwrap()
            .queue_wait_reason,
        Some(QueueWaitReason::Capacity)
    );
    release(&harness.workspace, prerequisite_id(&second));
    assert_eq!(
        harness.finished(&first.id).await.state,
        TaskState::Succeeded
    );
    assert_eq!(
        harness.finished(&second.id).await.state,
        TaskState::Succeeded
    );
    wait_until_running(client, prerequisite_id(&third)).await;
    release(&harness.workspace, prerequisite_id(&third));
    assert_eq!(
        harness.finished(&third.id).await.state,
        TaskState::Succeeded
    );
    harness.close().await;
}

#[tokio::test]
async fn accepts_the_business_task_in_the_last_active_slot() {
    let harness = Harness::with_prerequisite(Some("dependency-gate")).await;
    let client = &harness.client;
    single_slot(client).await;
    let mut settings = client.settings().await.unwrap();
    settings.max_active_tasks = 33;
    client.save_settings(&settings).await.unwrap();
    let source = handoff::start(&harness, "source").await;
    let request = harness.request("sleep");
    for _ in 0..32 {
        client.start(&request).await.unwrap();
    }
    assert_eq!(client.health().await.unwrap().active_tasks, 32);
    let target = client.handoff(&handoff::review(&source)).await.unwrap();
    assert_eq!(target.state, TaskState::Queued);
    let handoff = target.handoff.unwrap();
    assert_eq!(handoff.summary_status, Some(ContextSummaryStatus::Skipped));
    assert_eq!(
        handoff.summary_reason,
        Some(ContextSummaryReason::CapacityUnavailable)
    );
    assert!(handoff.summary_task_id.is_none());
    assert!(
        client
            .tasks_by_kind(TaskKind::ContextSummary)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(client.start(&request).await.unwrap_err().code, "queue_full");
    harness.close().await;
}

#[tokio::test]
async fn cancellation_transitions_both_queued_tasks_without_starting_either() {
    let harness = Harness::with_prerequisite(Some("dependency-gate")).await;
    let client = &harness.client;
    single_slot(client).await;
    let source = handoff::start(&harness, "source").await;
    let blocker = client.start(&harness.request("sleep")).await.unwrap();
    wait_until_running(client, &blocker.id).await;
    let target = client.handoff(&handoff::review(&source)).await.unwrap();
    let prerequisite = prerequisite_id(&target);
    assert_blocked(client, &target.id).await;
    let connection = database(&harness);
    connection
        .execute_batch(
            "CREATE TABLE cancellation_events(id TEXT);
         CREATE TRIGGER record_cancellation AFTER UPDATE ON tasks
         WHEN json_extract(NEW.data, '$.state') = 'cancelling'
         BEGIN INSERT INTO cancellation_events VALUES(NEW.id); END",
        )
        .unwrap();
    assert_eq!(
        client.cancel(&target.id).await.unwrap().state,
        TaskState::Cancelling
    );
    let target = harness.finished(&target.id).await;
    for task in [&target, &harness.finished(prerequisite).await] {
        assert_eq!(task.state, TaskState::Cancelled);
        assert!(task.started_at.is_none());
        let count: u32 = connection
            .query_row(
                "SELECT count(*) FROM cancellation_events WHERE id=?1",
                [&task.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
    }
    let handoff = target.handoff.unwrap();
    assert_eq!(handoff.summary_status, Some(ContextSummaryStatus::Aborted));
    assert_eq!(
        handoff.summary_reason,
        Some(ContextSummaryReason::Cancelled)
    );
    harness.close().await;
}

#[tokio::test]
async fn target_cancellation_reaps_a_running_prerequisite_and_its_descendants() {
    let harness = Harness::with_prerequisite(Some("descendant")).await;
    let client = &harness.client;
    let source = handoff::start(&harness, "source").await;
    let target = client.handoff(&handoff::review(&source)).await.unwrap();
    let prerequisite = prerequisite_id(&target);
    let heartbeat = harness.workspace.join("descendant.alive");
    tokio::time::timeout(Duration::from_secs(4), async {
        while !heartbeat.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_blocked(client, &target.id).await;
    client.cancel(&target.id).await.unwrap();
    let cancelled = harness.finished(&target.id).await;
    assert_eq!(cancelled.state, TaskState::Cancelled);
    assert!(cancelled.started_at.is_none());
    assert_eq!(
        harness.finished(prerequisite).await.state,
        TaskState::Cancelled
    );
    let length = std::fs::metadata(&heartbeat).unwrap().len();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(std::fs::metadata(&heartbeat).unwrap().len(), length);
    harness.close().await;
}

#[tokio::test]
async fn cancelling_only_a_prerequisite_allows_the_target_to_fall_back() {
    let harness = Harness::with_prerequisite(Some("dependency-gate")).await;
    let client = &harness.client;
    let source = handoff::start(&harness, "source").await;
    let target = client.handoff(&handoff::review(&source)).await.unwrap();
    let prerequisite = prerequisite_id(&target);
    wait_until_running(client, prerequisite).await;
    client.cancel(prerequisite).await.unwrap();
    let finished = harness.finished(&target.id).await;
    assert_eq!(finished.state, TaskState::Succeeded);
    let handoff = finished.handoff.unwrap();
    assert_eq!(handoff.summary_status, Some(ContextSummaryStatus::Fallback));
    assert_eq!(
        handoff.summary_reason,
        Some(ContextSummaryReason::Cancelled)
    );
    harness.close().await;
}

#[tokio::test]
async fn cancelling_a_target_during_dependency_completion_never_starts_it() {
    let harness = Harness::with_prerequisite(Some("dependency-gate")).await;
    let client = &harness.client;
    let source = handoff::start(&harness, "source").await;
    let mut settings = client.settings().await.unwrap();
    settings.max_concurrent_tasks = 2;
    settings = client.save_settings(&settings).await.unwrap();
    let blocker = client.start(&harness.request("sleep")).await.unwrap();
    wait_until_running(client, &blocker.id).await;
    let target = client.handoff(&handoff::review(&source)).await.unwrap();
    let prerequisite = prerequisite_id(&target);
    wait_until_running(client, prerequisite).await;
    settings.max_concurrent_tasks = 1;
    client.save_settings(&settings).await.unwrap();
    tokio::join!(async { release(&harness.workspace, prerequisite) }, async {
        client.cancel(&target.id).await.unwrap();
    });
    let cancelled = harness.finished(&target.id).await;
    assert_eq!(cancelled.state, TaskState::Cancelled);
    assert!(cancelled.started_at.is_none());
    harness.finished(prerequisite).await;
    client.cancel(&blocker.id).await.unwrap();
    harness.finished(&blocker.id).await;
    assert_eq!(
        client.task(&target.id).await.unwrap().state,
        TaskState::Cancelled
    );
    harness.close().await;
}

#[tokio::test]
async fn a_waiting_target_prevents_shared_worktree_cleanup() {
    let harness = Harness::with_prerequisite(Some("dependency-gate")).await;
    initialize_git_repository(&harness.workspace);
    let client = &harness.client;
    single_slot(client).await;
    let mut request = harness.request("source");
    request.worktree = Some(true);
    let source = client.start(&request).await.unwrap();
    let source = harness.finished(&source.id).await;
    let blocker = client.start(&harness.request("sleep")).await.unwrap();
    wait_until_running(client, &blocker.id).await;
    let target = client.handoff(&handoff::review(&source)).await.unwrap();
    assert_blocked(client, &target.id).await;
    let cleanup = CleanupWorktreeRequest {
        force: Some(true),
        delete_branch: Some(true),
    };
    assert_eq!(
        client
            .cleanup_session_worktree(&source.session_id, &cleanup)
            .await
            .unwrap_err()
            .code,
        "session_busy"
    );
    client.cancel(&target.id).await.unwrap();
    harness.finished(&target.id).await;
    harness.finished(prerequisite_id(&target)).await;
    client
        .cleanup_session_worktree(&source.session_id, &cleanup)
        .await
        .unwrap();
    harness.close().await;
}

#[tokio::test]
async fn active_target_keeps_the_finished_prerequisite_and_its_logs() {
    let harness = Harness::with_prerequisite(Some("dependency-gate")).await;
    let client = &harness.client;
    let source = handoff::start(&harness, "source").await;
    let mut request = handoff::review(&source);
    request.prompt = "sleep".into();
    let target = client.handoff(&request).await.unwrap();
    let prerequisite = prerequisite_id(&target);
    release(&harness.workspace, prerequisite);
    wait_until_running(client, &target.id).await;
    let log = harness
        .dir
        .path()
        .join(format!("data/logs/{prerequisite}.output.txt"));
    let preview = wait_for_cleanup_preview(client, 1).await;
    let result = client
        .cleanup_history(&CleanupHistoryRequest {
            before: preview.before,
        })
        .await
        .unwrap();
    assert_eq!(result.removed_tasks, 1);
    assert!(log.is_file());
    assert_eq!(
        client.task(prerequisite).await.unwrap().state,
        TaskState::Succeeded
    );
    client.cancel(&target.id).await.unwrap();
    harness.finished(&target.id).await;
    let preview = wait_for_cleanup_preview(client, 2).await;
    let result = client
        .cleanup_history(&CleanupHistoryRequest {
            before: preview.before,
        })
        .await
        .unwrap();
    assert_eq!(result.removed_tasks, 2);
    assert!(!log.exists());
    harness.close().await;
}

#[tokio::test]
async fn failed_group_insert_rolls_back_the_prerequisite_and_idempotency_key() {
    let harness = Harness::with_prerequisite(Some("dependency-gate")).await;
    let client = &harness.client;
    let source = handoff::start(&harness, "source").await;
    let mut request = handoff::review(&source);
    request.idempotency_key = Some("retry-atomic-group".into());
    let connection = database(&harness);
    connection
        .execute_batch(
            "CREATE TRIGGER reject_target BEFORE INSERT ON tasks
         WHEN NEW.idempotency_key = 'retry-atomic-group'
         BEGIN SELECT RAISE(ABORT, 'rejected target'); END",
        )
        .unwrap();
    assert_eq!(
        client.handoff(&request).await.unwrap_err().code,
        "storage_error"
    );
    assert_eq!(client.history_usage().await.unwrap().task_count, 1);
    assert_eq!(client.health().await.unwrap().active_tasks, 0);
    connection
        .execute_batch("DROP TRIGGER reject_target")
        .unwrap();
    let target = client.handoff(&request).await.unwrap();
    release(&harness.workspace, prerequisite_id(&target));
    assert_eq!(
        harness.finished(&target.id).await.state,
        TaskState::Succeeded
    );
    assert_eq!(client.history_usage().await.unwrap().task_count, 3);
    harness.close().await;
}

#[tokio::test]
async fn unpersisted_prerequisite_completion_releases_the_slot_and_falls_back() {
    let harness = Harness::with_prerequisite(Some("dependency-gate")).await;
    let client = &harness.client;
    single_slot(client).await;
    let source = handoff::start(&harness, "source").await;
    let connection = database(&harness);
    connection
        .execute_batch(
            "CREATE TRIGGER reject_prerequisite_completion BEFORE UPDATE ON tasks
         WHEN json_extract(NEW.data, '$.kind') = 'context_summary'
          AND json_extract(NEW.data, '$.state') = 'succeeded'
         BEGIN SELECT RAISE(ABORT, 'rejected prerequisite completion'); END",
        )
        .unwrap();
    let target = client.handoff(&handoff::review(&source)).await.unwrap();
    let prerequisite = prerequisite_id(&target);
    release(&harness.workspace, prerequisite);
    let finished = harness.finished(&target.id).await;
    assert_eq!(finished.state, TaskState::Succeeded);
    assert_eq!(
        client.task(prerequisite).await.unwrap().state,
        TaskState::Succeeded
    );
    let persisted_state: String = connection
        .query_row(
            "SELECT json_extract(data, '$.state') FROM tasks WHERE id=?1",
            [prerequisite],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(persisted_state, "running");
    let handoff = finished.handoff.unwrap();
    assert_eq!(handoff.summary_status, Some(ContextSummaryStatus::Fallback));
    assert_eq!(
        handoff.summary_reason,
        Some(ContextSummaryReason::ExecutionFailed)
    );
    harness.close().await;
}

#[tokio::test]
async fn restart_marks_unfinished_group_interrupted_without_replaying_it() {
    let harness = Harness::with_prerequisite(Some("dependency-gate")).await;
    let source = handoff::start(&harness, "source").await;
    let request = handoff::review(&source);
    let mut target = harness.client.handoff(&request).await.unwrap();
    let mut prerequisite = harness.client.task(prerequisite_id(&target)).await.unwrap();
    harness.client.shutdown().await.unwrap();
    harness.server.await.unwrap().unwrap();
    target.state = TaskState::Queued;
    prerequisite.state = TaskState::Running;
    let data = harness.dir.path().join("data");
    let connection = rusqlite::Connection::open(data.join("pivor.sqlite3")).unwrap();
    for task in [&target, &prerequisite] {
        connection
            .execute(
                "UPDATE tasks SET data=?1 WHERE id=?2",
                [serde_json::to_string(task).unwrap(), task.id.clone()],
            )
            .unwrap();
    }
    let server = tokio::spawn(pivor_service::serve(data.clone()));
    let client = connect(&data).await;
    let target = client.task(&target.id).await.unwrap();
    assert_eq!(target.state, TaskState::Interrupted);
    assert!(target.queue_wait_reason.is_none());
    let handoff = target.handoff.unwrap();
    assert_eq!(handoff.summary_status, Some(ContextSummaryStatus::Aborted));
    assert_eq!(
        handoff.summary_reason,
        Some(ContextSummaryReason::Interrupted)
    );
    assert_eq!(
        client.task(&prerequisite.id).await.unwrap().state,
        TaskState::Interrupted
    );
    assert_eq!(client.health().await.unwrap().active_tasks, 0);
    client.shutdown().await.unwrap();
    server.await.unwrap().unwrap();
}
