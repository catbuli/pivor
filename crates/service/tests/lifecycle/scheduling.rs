use super::*;

#[tokio::test]
async fn concurrency_limit_updates_without_stopping_running_tasks() {
    let harness = Harness::new().await;
    let mut settings = harness.client.settings().await.unwrap();
    for invalid in [0, MAX_CONCURRENT_TASKS + 1] {
        settings.max_concurrent_tasks = invalid;
        assert_eq!(
            harness
                .client
                .save_settings(&settings)
                .await
                .unwrap_err()
                .code,
            "invalid_settings"
        );
    }
    settings.max_concurrent_tasks = 2;
    settings = harness.client.save_settings(&settings).await.unwrap();
    let first = harness
        .client
        .start(&harness.request("sleep"))
        .await
        .unwrap();
    let second = harness
        .client
        .start(&harness.request("sleep"))
        .await
        .unwrap();
    wait_until_running(&harness.client, &first.id).await;
    wait_until_running(&harness.client, &second.id).await;
    let third = harness
        .client
        .start(&harness.request("sleep"))
        .await
        .unwrap();
    assert_eq!(third.state, TaskState::Queued);
    settings.max_concurrent_tasks = 1;
    settings = harness.client.save_settings(&settings).await.unwrap();
    harness.client.cancel(&first.id).await.unwrap();
    harness.finished(&first.id).await;
    assert_eq!(
        harness.client.task(&third.id).await.unwrap().state,
        TaskState::Queued
    );
    assert_eq!(
        harness.client.task(&second.id).await.unwrap().state,
        TaskState::Running
    );
    settings.max_concurrent_tasks = 3;
    harness.client.save_settings(&settings).await.unwrap();
    wait_until_running(&harness.client, &third.id).await;
    harness.client.cancel(&second.id).await.unwrap();
    harness.client.cancel(&third.id).await.unwrap();
    harness.finished(&second.id).await;
    harness.finished(&third.id).await;
    harness.close().await;
}

#[tokio::test]
async fn active_task_capacity_and_concurrency_apply_independently() {
    let harness = Harness::new().await;
    let client = &harness.client;
    let mut settings = client.settings().await.unwrap();
    settings.max_concurrent_tasks = 16;
    for invalid in [15, MAX_ACTIVE_TASKS + 1] {
        settings.max_active_tasks = invalid;
        assert_eq!(
            client.save_settings(&settings).await.unwrap_err().code,
            "invalid_settings"
        );
    }
    settings.max_active_tasks = 33;
    settings = client.save_settings(&settings).await.unwrap();

    let mut request = harness.request("dependency-gate");
    request.timeout_secs = Some(60);
    for _ in 0..16 {
        let task = client.start(&request).await.unwrap();
        wait_until_running(client, &task.id).await;
    }
    for _ in 16..33 {
        let task = client.start(&request).await.unwrap();
        assert_eq!(task.state, TaskState::Queued);
        assert_eq!(task.queue_wait_reason, Some(QueueWaitReason::Capacity));
    }
    let error = client.start(&request).await.unwrap_err();
    assert_eq!(error.code, "queue_full");
    assert!(error.message.contains("33"));

    settings.max_active_tasks = 32;
    settings = client.save_settings(&settings).await.unwrap();
    assert_eq!(client.health().await.unwrap().active_tasks, 33);
    assert_eq!(client.start(&request).await.unwrap_err().code, "queue_full");

    settings.max_active_tasks = MAX_ACTIVE_TASKS;
    client.save_settings(&settings).await.unwrap();
    assert_eq!(
        client.start(&request).await.unwrap().state,
        TaskState::Queued
    );
    assert_eq!(client.health().await.unwrap().active_tasks, 34);
    harness.close().await;
}

#[tokio::test]
async fn conflicting_directories_wait_while_independent_directories_use_free_slots() {
    let harness = Harness::new().await;
    let mut settings = harness.client.settings().await.unwrap();
    settings.max_concurrent_tasks = 3;
    settings.restrict_workspaces = false;
    settings.clis[0].permission = PermissionMode::AllowEdits;
    settings = harness.client.save_settings(&settings).await.unwrap();
    let child = harness.workspace.join("child");
    let other = harness.dir.path().join("workspace-other");
    std::fs::create_dir(&child).unwrap();
    std::fs::create_dir(&other).unwrap();
    let first = harness
        .client
        .start(&harness.request("sleep"))
        .await
        .unwrap();
    wait_until_running(&harness.client, &first.id).await;
    settings.clis[0].permission = PermissionMode::ReadOnly;
    harness.client.save_settings(&settings).await.unwrap();
    let mut request = harness.request("sleep");
    request.cwd = child.to_string_lossy().into_owned();
    let blocked = harness.client.start(&request).await.unwrap();
    assert_eq!(blocked.state, TaskState::Queued);
    request.cwd = other.to_string_lossy().into_owned();
    let independent = harness.client.start(&request).await.unwrap();
    wait_until_running(&harness.client, &independent.id).await;
    assert_eq!(
        harness.client.task(&blocked.id).await.unwrap().state,
        TaskState::Queued
    );
    harness.client.cancel(&first.id).await.unwrap();
    harness.finished(&first.id).await;
    wait_until_running(&harness.client, &blocked.id).await;
    harness.client.cancel(&blocked.id).await.unwrap();
    harness.client.cancel(&independent.id).await.unwrap();
    harness.finished(&blocked.id).await;
    harness.finished(&independent.id).await;
    harness.close().await;
}

#[tokio::test]
async fn saved_concurrent_directory_writes_allow_same_directory_tasks_after_restart() {
    let harness = Harness::new().await;
    let mut settings = harness.client.settings().await.unwrap();
    settings.max_concurrent_tasks = 2;
    settings.allow_concurrent_directory_writes = true;
    settings.clis[0].permission = PermissionMode::AllowEdits;
    harness.client.save_settings(&settings).await.unwrap();

    harness.client.shutdown().await.unwrap();
    harness.server.await.unwrap().unwrap();
    let data = harness.dir.path().join("data");
    let server = tokio::spawn(pivor_service::serve(data.clone()));
    let client = connect(&data).await;
    let harness = Harness {
        client,
        server,
        ..harness
    };

    let request = harness.request("sleep");
    let first = harness.client.start(&request).await.unwrap();
    let second = harness.client.start(&request).await.unwrap();
    wait_until_running(&harness.client, &first.id).await;
    wait_until_running(&harness.client, &second.id).await;
    assert_eq!(
        harness.client.task(&first.id).await.unwrap().state,
        TaskState::Running
    );
    harness.close().await;
}

#[tokio::test]
async fn enabling_concurrent_directory_writes_wakes_a_queued_same_directory_task() {
    let harness = Harness::new().await;
    let mut settings = harness.client.settings().await.unwrap();
    settings.max_concurrent_tasks = 2;
    settings.clis[0].permission = PermissionMode::AllowEdits;
    settings = harness.client.save_settings(&settings).await.unwrap();

    let request = harness.request("sleep");
    let first = harness.client.start(&request).await.unwrap();
    wait_until_running(&harness.client, &first.id).await;
    let second = harness.client.start(&request).await.unwrap();
    assert_eq!(second.state, TaskState::Queued);

    settings.allow_concurrent_directory_writes = true;
    harness.client.save_settings(&settings).await.unwrap();
    wait_until_running(&harness.client, &second.id).await;
    assert_eq!(
        harness.client.task(&first.id).await.unwrap().state,
        TaskState::Running
    );
    harness.close().await;
}

#[tokio::test]
async fn concurrent_idempotent_requests_run_once_and_conflicts_fail() {
    let harness = Harness::new().await;
    let mut request = harness.request("ready");
    request.idempotency_key = Some("same-operation".into());
    let (first, second) = tokio::join!(
        harness.client.start(&request),
        harness.client.start(&request)
    );
    let id = first.unwrap().id;
    assert_eq!(second.unwrap().id, id);
    assert_eq!(harness.finished(&id).await.state, TaskState::Succeeded);
    request.prompt = "different".into();
    assert_eq!(
        harness.client.start(&request).await.unwrap_err().code,
        "idempotency_conflict"
    );
    assert_eq!(harness.client.tasks().await.unwrap().len(), 1);
    harness.close().await;
}

#[tokio::test]
async fn cancellation_cleans_descendants_and_queued_tasks() {
    let harness = Harness::new().await;
    let mut settings = harness.client.settings().await.unwrap();
    settings.max_concurrent_tasks = 1;
    harness.client.save_settings(&settings).await.unwrap();
    let active = harness
        .client
        .start(&harness.request("descendant"))
        .await
        .unwrap();
    wait_until_running(&harness.client, &active.id).await;
    let queued = harness
        .client
        .start(&harness.request("ready"))
        .await
        .unwrap();
    assert_eq!(queued.state, TaskState::Queued);
    harness.client.cancel(&queued.id).await.unwrap();
    let cancelled = harness.finished(&queued.id).await;
    assert_eq!(cancelled.state, TaskState::Cancelled);
    assert!(cancelled.started_at.is_none());
    let heartbeat = harness.workspace.join("descendant.alive");
    for _ in 0..100 {
        if heartbeat.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(heartbeat.exists());
    harness.client.cancel(&active.id).await.unwrap();
    assert_eq!(
        harness.finished(&active.id).await.state,
        TaskState::Cancelled
    );
    let length = std::fs::metadata(&heartbeat).unwrap().len();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(std::fs::metadata(heartbeat).unwrap().len(), length);
    harness.close().await;
}

#[tokio::test]
async fn progress_timestamps_and_queue_positions_follow_execution_order() {
    let harness = Harness::new().await;
    let mut settings = harness.client.settings().await.unwrap();
    settings.max_concurrent_tasks = 1;
    harness.client.save_settings(&settings).await.unwrap();
    let running = harness
        .client
        .start(&harness.request("sleep"))
        .await
        .unwrap();
    let progress = harness
        .client
        .start(&harness.request("progress"))
        .await
        .unwrap();
    let queued = harness
        .client
        .start(&harness.request("sleep"))
        .await
        .unwrap();
    assert_eq!(
        harness
            .client
            .task(&progress.id)
            .await
            .unwrap()
            .queue_position,
        Some(1)
    );
    assert_eq!(
        harness
            .client
            .task(&queued.id)
            .await
            .unwrap()
            .queue_position,
        Some(2)
    );
    harness.client.cancel(&queued.id).await.unwrap();
    let cancelled = harness.finished(&queued.id).await;
    assert!(cancelled.started_at.is_none());
    assert!(cancelled.finished_at.is_some());
    harness.client.cancel(&running.id).await.unwrap();
    harness.finished(&running.id).await;
    let completed = harness.finished(&progress.id).await;
    assert_eq!(completed.state, TaskState::Succeeded);
    assert!(completed.queue_position.is_none());
    assert!(completed.started_at.as_ref().unwrap() <= completed.finished_at.as_ref().unwrap());
    assert!(completed.last_activity_at.is_some());
    assert!(
        completed
            .events
            .iter()
            .all(|event| event.occurred_at.is_some())
    );
    let steps: Vec<_> = completed
        .events
        .iter()
        .flat_map(|event| &event.steps)
        .filter(|step| step.id.as_deref() == Some("command-1"))
        .collect();
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0].state, ExecutionStepState::Running);
    assert_eq!(steps[1].state, ExecutionStepState::Completed);
    assert_eq!(steps[0].title, "cargo check");
    assert_eq!(steps[0].kind, Some(ExecutionStepKind::Command));
    assert_eq!(steps[1].exit_code, Some(0));
    harness.close().await;
}
