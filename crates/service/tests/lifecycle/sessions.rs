use super::*;

#[tokio::test]
async fn resume_retries_append_once_and_reject_stale_rounds() {
    let harness = Harness::new().await;
    let task = harness
        .client
        .start(&harness.request("remember:once"))
        .await
        .unwrap();
    harness.finished(&task.id).await;
    let mut request = harness.continuation(&task.id, "recall");
    request.idempotency_key = Some("resume-once".into());
    let (first, second) = tokio::join!(
        harness.client.resume(&request),
        harness.client.resume(&request)
    );
    let first = first.unwrap();
    assert_eq!(second.unwrap().id, first.id);
    let result = harness.finished(&first.id).await;
    assert_eq!(result.output, "once");
    assert_eq!(harness.client.resume(&request).await.unwrap().id, first.id);
    let history: Vec<String> = serde_json::from_slice(
        &std::fs::read(
            harness
                .workspace
                .join(format!("{}.json", result.provider_session_id.unwrap())),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(history, ["remember:once", "recall"]);
    request.prompt = "different".into();
    assert_eq!(
        harness.client.resume(&request).await.unwrap_err().code,
        "idempotency_conflict"
    );
    request.idempotency_key = None;
    assert_eq!(
        harness.client.resume(&request).await.unwrap_err().code,
        "session_advanced"
    );
    assert_eq!(harness.client.tasks().await.unwrap().len(), 2);
    harness.close().await;
}

#[tokio::test]
async fn resume_checks_session_state_and_current_workspace_authorization() {
    let harness = Harness::new().await;
    let missing = harness
        .client
        .start(&harness.request("no-session"))
        .await
        .unwrap();
    harness.finished(&missing.id).await;
    assert_eq!(
        harness
            .client
            .resume(&harness.continuation(&missing.id, "recall"))
            .await
            .unwrap_err()
            .code,
        "session_unavailable"
    );
    let active = harness
        .client
        .start(&harness.request("sleep"))
        .await
        .unwrap();
    assert_eq!(
        harness
            .client
            .resume(&harness.continuation(&active.id, "recall"))
            .await
            .unwrap_err()
            .code,
        "session_busy"
    );
    harness.client.cancel(&active.id).await.unwrap();
    harness.finished(&active.id).await;
    let original = harness
        .client
        .start(&harness.request("ready"))
        .await
        .unwrap();
    harness.finished(&original.id).await;
    let mut request = harness.continuation(&original.id, "");
    assert_eq!(
        harness.client.resume(&request).await.unwrap_err().code,
        "invalid_request"
    );
    request.prompt = "recall".into();
    let mut settings = harness.client.settings().await.unwrap();
    let workspaces = std::mem::take(&mut settings.workspaces);
    settings = harness.client.save_settings(&settings).await.unwrap();
    assert_eq!(
        harness.client.resume(&request).await.unwrap_err().code,
        "workspace_denied"
    );
    settings.workspaces = workspaces;
    settings.clis[0].enabled = false;
    harness.client.save_settings(&settings).await.unwrap();
    assert_eq!(
        harness.client.resume(&request).await.unwrap_err().code,
        "cli_unavailable"
    );
    harness.close().await;
}

#[tokio::test]
async fn resume_never_reports_a_replacement_or_missing_session_as_success() {
    let harness = Harness::new().await;
    let task = harness
        .client
        .start(&harness.request("ready"))
        .await
        .unwrap();
    let original = harness.finished(&task.id).await;
    let resumed = harness
        .client
        .resume(&harness.continuation(&task.id, "wrong-session"))
        .await
        .unwrap();
    let failed = harness.finished(&resumed.id).await;
    assert_eq!(failed.state, TaskState::Failed);
    assert!(failed.error.unwrap().contains("session ID"));
    assert_eq!(failed.provider_session_id, original.provider_session_id);
    std::fs::remove_file(
        harness
            .workspace
            .join(format!("{}.json", original.provider_session_id.unwrap())),
    )
    .unwrap();
    let missing = harness
        .client
        .resume(&harness.continuation(&failed.id, "recall"))
        .await
        .unwrap();
    let result = harness.finished(&missing.id).await;
    assert_eq!(result.state, TaskState::Failed);
    assert_eq!(result.exit_code, Some(4));
    assert!(result.provider_session_id.is_some());
    harness.close().await;
}

#[tokio::test]
async fn queued_continuations_reserve_the_session_and_keep_it_after_cancellation() {
    let harness = Harness::new().await;
    let mut settings = harness.client.settings().await.unwrap();
    settings.max_concurrent_tasks = 1;
    harness.client.save_settings(&settings).await.unwrap();
    let original = harness
        .client
        .start(&harness.request("remember:kept context"))
        .await
        .unwrap();
    harness.finished(&original.id).await;
    let blocker = harness
        .client
        .start(&harness.request("sleep"))
        .await
        .unwrap();
    let request = harness.continuation(&original.id, "recall");
    let queued = harness.client.resume(&request).await.unwrap();
    assert_eq!(queued.state, TaskState::Queued);
    assert_eq!(
        harness.client.resume(&request).await.unwrap_err().code,
        "session_busy"
    );
    harness.client.cancel(&queued.id).await.unwrap();
    let cancelled = harness.finished(&queued.id).await;
    assert_eq!(cancelled.state, TaskState::Cancelled);
    assert!(cancelled.started_at.is_none());
    assert!(cancelled.provider_session_id.is_some());
    harness.client.cancel(&blocker.id).await.unwrap();
    harness.finished(&blocker.id).await;
    let continued = harness
        .client
        .resume(&harness.continuation(&queued.id, "recall"))
        .await
        .unwrap();
    assert_eq!(harness.finished(&continued.id).await.output, "kept context");
    harness.close().await;
}

#[tokio::test]
async fn persisted_sessions_resume_after_service_restart() {
    let harness = Harness::new().await;
    let mut request = harness.request("remember:persisted context");
    request.reasoning_effort = Some("high".to_owned());
    let task = harness.client.start(&request).await.unwrap();
    harness.finished(&task.id).await;
    let data = harness.dir.path().join("data");
    harness.client.shutdown().await.unwrap();
    harness.server.await.unwrap().unwrap();
    let server = tokio::spawn(pivor_service::serve(data.clone()));
    let client = connect(&data).await;
    assert_eq!(
        client.task(&task.id).await.unwrap().reasoning_effort,
        Some("high".to_owned())
    );
    let directory = client
        .sessions(&ListSessionsRequest {
            cwd: Some(harness.workspace.to_string_lossy().into_owned()),
            cli_id: Some(CliId::Codex),
            query: Some("persisted".into()),
            page: None,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(directory.sessions.len(), 1);
    let found = client
        .session(&GetSessionRequest {
            session_id: directory.sessions[0].id.clone(),
            cursor: None,
            limit: None,
        })
        .await
        .unwrap();
    assert_eq!(found.session.id, task.session_id);
    let resumed = client
        .resume(&ResumeTaskRequest {
            task_id: found.session.latest_task_id,
            prompt: "recall".into(),
            files: None,
            output_schema: None,
            idempotency_key: Some("after-restart".into()),
            timeout_secs: Some(10),
            model: None,
            reasoning_effort: Some("low".to_owned()),
            permission: None,
            caller: None,
        })
        .await
        .unwrap();
    let result = client
        .wait(&WaitTaskRequest {
            task_id: resumed.id.clone(),
            timeout_secs: Some(10),
        })
        .await
        .unwrap();
    assert_eq!(result.state, TaskState::Succeeded, "{result:?}");
    assert_eq!(result.output, "persisted context");
    assert_eq!(result.reasoning_effort, Some("low".to_owned()));
    assert_eq!(result.session_id, task.session_id);
    assert_eq!(result.parent_task_id, Some(task.id));
    client.shutdown().await.unwrap();
    server.await.unwrap().unwrap();
}

#[tokio::test]
async fn session_directory_reports_busy_and_missing_native_sessions_and_rejects_invalid_queries() {
    let harness = Harness::new().await;
    let workspace = harness.workspace.join("Café workspace");
    std::fs::create_dir(&workspace).unwrap();
    let mut request = harness.request("no-session");
    request.cwd = workspace.to_string_lossy().into_owned();
    let unavailable = harness.client.start(&request).await.unwrap();
    harness.finished(&unavailable.id).await;
    request.prompt = "sleep".into();
    let active = harness.client.start(&request).await.unwrap();
    let directory = harness
        .client
        .sessions(&ListSessionsRequest {
            cwd: Some(request.cwd.clone()),
            page: None,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(directory.sessions.len(), 2);
    assert_eq!(directory.sessions[0].id, active.session_id);
    assert!(!directory.sessions[0].state.is_terminal());
    assert_eq!(directory.sessions[1].id, unavailable.session_id);
    assert!(!directory.sessions[1].has_native_session);
    assert_eq!(
        harness
            .client
            .sessions(&ListSessionsRequest {
                limit: Some(0),
                page: None,
                ..Default::default()
            })
            .await
            .unwrap_err()
            .code,
        "invalid_request"
    );
    assert_eq!(
        harness
            .client
            .sessions(&ListSessionsRequest {
                limit: Some(51),
                page: None,
                ..Default::default()
            })
            .await
            .unwrap_err()
            .code,
        "invalid_request"
    );
    for cursor in ["bad", "-1:1", "999999:1", "1:0", "1:99"] {
        assert_eq!(
            harness
                .client
                .sessions(&ListSessionsRequest {
                    cursor: Some(cursor.into()),
                    page: None,
                    ..Default::default()
                })
                .await
                .unwrap_err()
                .code,
            "invalid_cursor"
        );
    }
    assert_eq!(
        harness
            .client
            .sessions(&ListSessionsRequest {
                cwd: Some("relative".into()),
                page: None,
                ..Default::default()
            })
            .await
            .unwrap_err()
            .code,
        "invalid_workspace"
    );
    assert_eq!(
        harness
            .client
            .session(&GetSessionRequest {
                session_id: "missing".into(),
                cursor: None,
                limit: None
            })
            .await
            .unwrap_err()
            .code,
        "session_not_found"
    );
    assert_eq!(
        harness
            .client
            .session(&GetSessionRequest {
                session_id: active.session_id.clone(),
                cursor: Some("bad".into()),
                limit: None
            })
            .await
            .unwrap_err()
            .code,
        "invalid_cursor"
    );
    let mut settings = harness.client.settings().await.unwrap();
    settings.workspaces.clear();
    harness.client.save_settings(&settings).await.unwrap();
    assert_eq!(
        harness
            .client
            .sessions(&ListSessionsRequest::default())
            .await
            .unwrap()
            .sessions
            .len(),
        2
    );
    harness.client.cancel(&active.id).await.unwrap();
    harness.finished(&active.id).await;
    harness.close().await;
}
