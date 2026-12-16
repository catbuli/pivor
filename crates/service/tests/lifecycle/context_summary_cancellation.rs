use super::{
    context_summary::{configure, delivered, request, resolution, summary_id},
    handoff::start,
    *,
};
use std::path::Path;

async fn running_workspace(harness: &Harness, target: &TaskRecord) -> PathBuf {
    let id = summary_id(target);
    wait_until_running(&harness.client, id).await;
    let summary = harness.client.task(id).await.unwrap();
    let path = PathBuf::from(summary.cwd);
    assert!(
        path.starts_with(
            harness
                .dir
                .path()
                .join("data/context-summary")
                .canonicalize()
                .unwrap()
        )
    );
    assert!(!path.starts_with(harness.workspace.canonicalize().unwrap()));
    tokio::time::timeout(Duration::from_secs(4), async {
        while !path.join("summary-descendant.alive").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    path
}

#[tokio::test]
async fn cancelling_summary_keeps_target_and_cancelling_target_aborts_summary() {
    let h = Harness::new().await;
    configure(&h, CliId::Codex, 1).await;
    let source = start(&h, "summary-source:gate").await;
    let mut settings = h.client.settings().await.unwrap();
    let cli = settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Codex)
        .unwrap();
    cli.permission = PermissionMode::AllowEdits;
    cli.interactive_approval = true;
    let agent: AgentConfig = serde_json::from_value(json!({
        "id": "agt_summary-target",
        "name": "Review target",
        "cli_id": "claude",
        "enabled": true,
        "instructions": "Private target role instructions",
    }))
    .unwrap();
    settings.agents.push(agent.clone());
    h.client.save_settings(&settings).await.unwrap();
    let mut req = request(&source, CliId::Codex);
    req.cli_id = None;
    req.agent_id = Some(agent.id);
    req.prompt = "Private new target instruction".into();
    let (connected, ready) = tokio::sync::oneshot::channel();
    let (updates, mut events) = tokio::sync::mpsc::unbounded_channel();
    let client = h.client.clone();
    let stream = tokio::spawn(async move {
        client
            .watch_task_events(
                || {
                    let _ = connected.send(());
                },
                |event| {
                    let _ = updates.send(event);
                },
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(4), ready)
        .await
        .unwrap()
        .unwrap();
    let target = h.client.handoff(&req).await.unwrap();
    assert_eq!(
        target.queue_wait_reason,
        Some(QueueWaitReason::ContextSummary)
    );
    let workspace = running_workspace(&h, &target).await;
    let args = fixture_arguments(&workspace);
    let input = args.last().unwrap();
    assert!(input.contains("summary-mode:gate"));
    assert!(!input.contains(&req.prompt));
    assert!(!input.contains(&source.prompt));
    assert!(!input.contains("Private target role instructions"));
    let summary = h.client.task(summary_id(&target)).await.unwrap();
    let db = rusqlite::Connection::open(h.dir.path().join("data/pivor.sqlite3")).unwrap();
    let (record, saved_request): (String, String) = db
        .query_row(
            "SELECT data, request FROM tasks WHERE id = ?1",
            [&summary.id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert!(!record.contains("summary-mode:gate"));
    assert_eq!(saved_request, "{}");
    assert!(
        !std::fs::read_to_string(h.dir.path().join("data/pivor.log"))
            .unwrap()
            .contains("summary-mode:gate")
    );
    h.client.cancel(&summary.id).await.unwrap();
    let finished = h.finished(&target.id).await;
    assert_eq!(finished.state, TaskState::Succeeded);
    resolution(
        &finished,
        ContextSummaryStatus::Fallback,
        Some(ContextSummaryReason::Cancelled),
    );
    assert!(delivered(&h).contains("summary-mode:gate"));
    assert!(delivered(&h).contains("Private target role instructions"));
    assert_eq!(h.finished(&summary.id).await.state, TaskState::Cancelled);
    assert!(!workspace.exists());
    let mut initial_wait = false;
    let mut system_finished = false;
    tokio::time::timeout(Duration::from_secs(4), async {
        while let Some(event) = events.recv().await {
            if event.task_id == summary.id && event.state == TaskState::Cancelled {
                assert_eq!(event.kind, TaskKind::ContextSummary);
                system_finished = true;
            }
            if event.task_id != target.id || event.state != TaskState::Queued {
                continue;
            }
            assert_eq!(event.kind, TaskKind::Standard);
            if event.summary_status == Some(ContextSummaryStatus::Pending) {
                assert_eq!(
                    event.queue_wait_reason,
                    Some(QueueWaitReason::ContextSummary)
                );
                initial_wait = true;
            } else if event.summary_status == Some(ContextSummaryStatus::Fallback) {
                assert_ne!(
                    event.queue_wait_reason,
                    Some(QueueWaitReason::ContextSummary)
                );
                return;
            }
        }
        panic!("Task stream closed before the target received the fallback update")
    })
    .await
    .unwrap();
    assert!(initial_wait && system_finished);
    stream.abort();

    let target = h.client.handoff(&req).await.unwrap();
    let workspace = running_workspace(&h, &target).await;
    h.client.cancel(&target.id).await.unwrap();
    let finished = h.finished(&target.id).await;
    assert_eq!(finished.state, TaskState::Cancelled);
    assert!(finished.started_at.is_none());
    resolution(
        &finished,
        ContextSummaryStatus::Aborted,
        Some(ContextSummaryReason::Cancelled),
    );
    assert_eq!(
        h.finished(summary_id(&target)).await.state,
        TaskState::Cancelled
    );
    assert!(!workspace.exists());
    h.close().await;
}

#[tokio::test]
async fn hard_deadline_applies_to_continuous_output_and_inactivity_timeout_is_reused() {
    let h = Harness::with_execution_options(None, Some(Duration::from_secs(2))).await;
    configure(&h, CliId::Codex, 1).await;
    for (mode, inactivity) in [("deadline", None), ("inactive", Some(1))] {
        let mut settings = h.client.settings().await.unwrap();
        settings.task_inactivity_timeout_secs = inactivity;
        settings.task_inactivity_warning_secs = None;
        h.client.save_settings(&settings).await.unwrap();
        let source = start(&h, &format!("summary-source:{mode}")).await;
        let target = h
            .client
            .handoff(&request(&source, CliId::Codex))
            .await
            .unwrap();
        let workspace = running_workspace(&h, &target).await;
        let result = h.finished(&target.id).await;
        assert_eq!(result.state, TaskState::Succeeded);
        resolution(
            &result,
            ContextSummaryStatus::Fallback,
            Some(ContextSummaryReason::Timeout),
        );
        let summary = h.finished(summary_id(&target)).await;
        assert_eq!(
            summary.failure.unwrap().category,
            TaskFailureCategory::Timeout
        );
        assert!(!workspace.exists());
    }
    h.close().await;
}

#[tokio::test]
async fn capacity_counts_queued_summaries_and_replay_reuses_the_registered_pair() {
    let h = Harness::new().await;
    configure(&h, CliId::Codex, 1).await;
    let source = start(&h, "summary-source:gate").await;
    let mut req = request(&source, CliId::Codex);
    req.idempotency_key = Some("gated-summary".into());
    let (first, replay) = tokio::join!(h.client.handoff(&req), h.client.handoff(&req));
    let first = first.unwrap();
    let replay = replay.unwrap();
    assert_eq!(first.id, replay.id);
    assert_eq!(summary_id(&first), summary_id(&replay));
    let first_workspace = running_workspace(&h, &first).await;
    req.idempotency_key = None;
    let second = h.client.handoff(&req).await.unwrap();
    let second_workspace = h.client.task(summary_id(&second)).await.unwrap().cwd;
    assert_eq!(
        h.client.task(summary_id(&second)).await.unwrap().state,
        TaskState::Queued
    );
    assert_eq!(std::fs::read_dir(&second_workspace).unwrap().count(), 0);
    let third = h.client.handoff(&req).await.unwrap();
    resolution(
        &third,
        ContextSummaryStatus::Skipped,
        Some(ContextSummaryReason::CapacityUnavailable),
    );
    assert!(third.handoff.as_ref().unwrap().summary_task_id.is_none());
    assert_eq!(
        std::fs::read_dir(first_workspace.parent().unwrap())
            .unwrap()
            .count(),
        2
    );
    h.client.cancel(&second.id).await.unwrap();
    assert_eq!(
        h.finished(summary_id(&second)).await.state,
        TaskState::Cancelled
    );
    h.client.cancel(&first.id).await.unwrap();
    assert_eq!(
        h.finished(summary_id(&first)).await.state,
        TaskState::Cancelled
    );
    assert_eq!(h.finished(&third.id).await.state, TaskState::Succeeded);
    assert!(!Path::new(&second_workspace).exists());
    assert!(!first_workspace.exists());
    h.close().await;
}
