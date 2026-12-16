use super::*;

pub(super) fn review(source: &TaskRecord) -> HandoffTaskRequest {
    serde_json::from_value(json!({
        "source_task_id": source.id,
        "cli_id": "claude",
        "prompt": "Review the changes"
    }))
    .unwrap()
}

pub(super) async fn start(harness: &Harness, prompt: &str) -> TaskRecord {
    let task = harness
        .client
        .start(&harness.request(prompt))
        .await
        .unwrap();
    harness.finished(&task.id).await
}

pub(super) async fn handoff(harness: &Harness, request: &HandoffTaskRequest) -> TaskRecord {
    let task = harness.client.handoff(request).await.unwrap();
    let task = harness.finished(&task.id).await;
    assert_eq!(task.state, TaskState::Succeeded, "{:?}", task.error);
    task
}

pub(super) async fn rejected(client: &ServiceClient, request: &HandoffTaskRequest, code: &str) {
    assert_eq!(client.handoff(request).await.unwrap_err().code, code);
}

#[tokio::test]
async fn handoff_starts_one_independent_session_and_both_sessions_resume_after_restart() {
    let harness = Harness::new().await;
    let mut settings = harness.client.settings().await.unwrap();
    for cli in &mut settings.clis {
        cli.permission = PermissionMode::AllowEdits;
    }
    harness.client.save_settings(&settings).await.unwrap();
    let source = start(&harness, "remember:private").await;
    let mut request = review(&source);
    request.output_schema =
        Some(json!({"required":["answer"],"properties":{"answer":{"type":"string"}}}));
    request.idempotency_key = Some("one-review".into());
    let (first, second) = tokio::join!(
        harness.client.handoff(&request),
        harness.client.handoff(&request)
    );
    let target = harness.finished(&first.unwrap().id).await;
    assert_eq!(second.unwrap().id, target.id);
    assert_eq!(target.state, TaskState::Succeeded);
    assert_eq!(target.validation, Some(OutputValidation::Valid));
    assert_eq!(target.cli_id, CliId::Claude);
    assert_eq!(target.permission, Some(PermissionMode::ReadOnly));
    let context = target.permission_context.as_ref().unwrap();
    assert_eq!(context.source, PermissionSource::HandoffDefault);
    assert_eq!(context.previous_permission, None);
    assert_eq!(context.requested, None);
    assert_eq!(target.session_id, target.id);
    assert_ne!(target.session_id, source.session_id);
    assert_ne!(target.provider_session_id, source.provider_session_id);
    assert!(target.parent_task_id.is_none());
    let args = fixture_arguments(&harness.workspace);
    assert_eq!(args.last(), Some(&request.prompt));
    assert!(args.windows(2).any(|a| a == ["--permission-mode", "plan"]));
    assert!(!args.iter().any(|arg| arg == "--resume"));
    let origin = target.handoff.as_ref().unwrap();
    assert_eq!(origin.source_cli_id, CliId::Codex);
    assert_eq!(origin.source_task_id, source.id);
    assert_eq!(origin.source_session_id, source.session_id);
    assert!(!origin.include_prompt && !origin.include_output && !origin.include_changes);

    harness.client.shutdown().await.unwrap();
    harness.server.await.unwrap().unwrap();
    let data = harness.dir.path().join("data");
    let server = tokio::spawn(pivor_service::serve(data.clone()));
    let harness = Harness {
        client: connect(&data).await,
        server,
        ..harness
    };
    let client = &harness.client;
    assert_eq!(
        client.task(&target.id).await.unwrap().validation,
        target.validation
    );
    assert!(client.task(&source.id).await.unwrap().validation.is_none());
    let detail = client
        .session(&GetSessionRequest {
            session_id: target.session_id.clone(),
            cursor: None,
            limit: None,
        })
        .await
        .unwrap();
    assert_eq!(detail.session.handoff.unwrap().source_task_id, source.id);
    for (original, answer) in [(&target, "nothing remembered"), (&source, "private")] {
        let next = client
            .resume(&harness.continuation(&original.id, "recall"))
            .await
            .unwrap();
        let next = harness.finished(&next.id).await;
        assert_eq!(next.session_id, original.session_id);
        assert_eq!(next.parent_task_id.as_ref(), Some(&original.id));
        assert_eq!(next.provider_session_id, original.provider_session_id);
        assert_eq!(next.permission, original.permission);
        assert_eq!(
            next.permission_context
                .as_ref()
                .unwrap()
                .previous_permission,
            original.permission
        );
        assert_eq!(next.output, answer);
        assert!(next.validation.is_none());
        assert_eq!(next.handoff.is_some(), original.handoff.is_some());
    }
    assert_eq!(client.handoff(&request).await.unwrap().id, target.id);
    request.include_output = Some(true);
    rejected(client, &request, "idempotency_conflict").await;
    request.idempotency_key = None;
    rejected(client, &request, "session_advanced").await;
    assert_eq!(client.tasks().await.unwrap().len(), 4);
    harness.close().await;
}

#[tokio::test]
async fn handoff_shares_only_selected_context_from_the_requested_turn() {
    let harness = Harness::new().await;
    let source = start(&harness, "remember:private").await;
    let next = harness
        .client
        .resume(&harness.continuation(&source.id, "long-output"))
        .await
        .unwrap();
    let next = harness.finished(&next.id).await;
    assert!(next.output_truncated);
    for share_output in [false, true] {
        let mut request = review(&next);
        request.include_prompt = Some(!share_output);
        request.include_output = Some(share_output);
        let target = handoff(&harness, &request).await;
        assert_eq!(target.prompt, request.prompt);
        let origin = target.handoff.unwrap();
        assert_eq!(origin.source_task_id, next.id);
        assert_eq!(origin.source_session_id, source.session_id);
        let args = fixture_arguments(&harness.workspace);
        let sent = args.last().unwrap();
        assert!(sent.contains(&request.prompt));
        assert!(!sent.contains("remember:private"));
        assert!(!sent.contains(next.provider_session_id.as_deref().unwrap()));
        assert_eq!(sent.contains("long-output"), !share_output);
        assert_eq!(sent.contains("€✓"), share_output);
        assert!(sent.matches("€✓").count() * "€✓".len() <= 8192);
    }
    harness.close().await;
}

#[tokio::test]
async fn handoff_requires_a_finished_turn_and_current_permissions_but_no_native_session() {
    let harness = Harness::new().await;
    let client = &harness.client;
    let active = client.start(&harness.request("sleep")).await.unwrap();
    rejected(client, &review(&active), "session_busy").await;
    client.cancel(&active.id).await.unwrap();
    harness.finished(&active.id).await;
    let source = start(&harness, "no-session").await;
    assert!(source.provider_session_id.is_none());
    let mut request = review(&source);
    request.permission = Some(PermissionMode::AllowEdits);
    rejected(client, &request, "permission_escalation_denied").await;
    let mut settings = client.settings().await.unwrap();
    settings
        .clis
        .iter_mut()
        .find(|a| a.id == CliId::Claude)
        .unwrap()
        .permission = PermissionMode::AllowEdits;
    settings = client.save_settings(&settings).await.unwrap();
    let target = handoff(&harness, &request).await;
    assert_eq!(target.permission, Some(PermissionMode::AllowEdits));
    assert!(
        fixture_arguments(&harness.workspace)
            .windows(2)
            .any(|a| a == ["--permission-mode", "acceptEdits"])
    );
    let next = client
        .resume(&harness.continuation(&target.id, "recall"))
        .await
        .unwrap();
    assert_eq!(
        harness.finished(&next.id).await.permission,
        Some(PermissionMode::ReadOnly)
    );
    settings.workspaces.clear();
    client.save_settings(&settings).await.unwrap();
    rejected(client, &request, "workspace_denied").await;
    harness.close().await;
}

#[tokio::test]
async fn handoff_rejects_unknown_gateway_outcomes_and_unsupported_read_only_mode() {
    let harness = Harness::new().await;
    let client = &harness.client;
    let mut source = harness.request("detached");
    source.cli_id = Some(CliId::Hermes);
    let detached = client.start(&source).await.unwrap();
    let detached = harness.finished(&detached.id).await;
    assert_eq!(detached.state, TaskState::Interrupted);
    rejected(client, &review(&detached), "session_outcome_unknown").await;
    let failed = start(&harness, "provider-rate-limit").await;
    assert_eq!(failed.state, TaskState::Failed);
    let mut request = review(&failed);
    request.cli_id = Some(CliId::Hermes);
    rejected(client, &request, "unsupported_permission").await;
    request.cli_id = Some(CliId::Claude);
    let target = handoff(&harness, &request).await;
    assert_eq!(target.handoff.unwrap().source_task_id, failed.id);
    harness.close().await;
}

#[tokio::test]
async fn queued_handoff_rechecks_the_shared_branch_before_starting_the_cli() {
    let harness = Harness::new().await;
    initialize_git_repository(&harness.workspace);
    let client = &harness.client;
    let mut settings = client.settings().await.unwrap();
    settings.max_concurrent_tasks = 1;
    client.save_settings(&settings).await.unwrap();
    let mut request = harness.request("source");
    request.worktree = Some(true);
    let source = client.start(&request).await.unwrap();
    let source = harness.finished(&source.id).await;
    let path = std::path::Path::new(source.worktree_path.as_deref().unwrap());
    let original_args = fixture_arguments(path);
    let blocker = client.start(&harness.request("sleep")).await.unwrap();
    wait_until_running(client, &blocker.id).await;
    let queued = client.handoff(&review(&source)).await.unwrap();
    assert_eq!(queued.state, TaskState::Queued);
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
    assert!(
        std::process::Command::new("git")
            .current_dir(path)
            .args(["checkout", "-qb", "unrelated"])
            .status()
            .unwrap()
            .success()
    );
    client.cancel(&blocker.id).await.unwrap();
    harness.finished(&blocker.id).await;
    let failed = harness.finished(&queued.id).await;
    assert_eq!(failed.state, TaskState::Failed);
    assert!(failed.error.unwrap().contains("branch"));
    assert_eq!(fixture_arguments(path), original_args);
    rejected(client, &review(&source), "worktree_changed").await;
    harness.close().await;
}

#[tokio::test]
async fn requested_git_context_is_required_and_combines_with_a_single_instruction_block() {
    let harness = Harness::new().await;
    let source = start(&harness, "source prompt").await;
    let mut request = review(&source);
    request.include_prompt = Some(true);
    request.include_output = Some(true);
    request.include_changes = Some(true);
    let original_args = fixture_arguments(&harness.workspace);
    let task = harness.client.handoff(&request).await.unwrap();
    let failed = harness.finished(&task.id).await;
    assert_eq!(failed.state, TaskState::Failed);
    assert!(failed.error.unwrap().contains("Git"));
    assert_eq!(fixture_arguments(&harness.workspace), original_args);

    initialize_git_repository(&harness.workspace);
    std::fs::write(harness.workspace.join("README.md"), "changed body").unwrap();
    request.files = Some(vec!["README.md".into()]);
    let target = handoff(&harness, &request).await;
    assert_eq!(target.files, request.files);
    let args = fixture_arguments(&harness.workspace);
    let sent = args.last().unwrap();
    assert_eq!(sent.matches("Task instructions:").count(), 1);
    assert!(sent.ends_with(&request.prompt));
    assert!(sent.contains(&source.prompt));
    assert!(sent.contains(&source.output));
    assert!(sent.contains("README.md"));
    assert!(!sent.contains("changed body"));
    let resumed = harness
        .client
        .resume(&harness.continuation(&target.id, "continue"))
        .await
        .unwrap();
    assert_eq!(
        harness.finished(&resumed.id).await.state,
        TaskState::Succeeded
    );
    assert_eq!(
        fixture_arguments(&harness.workspace).last().unwrap(),
        "continue"
    );
    harness.close().await;
}

#[tokio::test]
async fn shared_git_context_covers_committed_and_live_changes_only_in_the_task_directory() {
    let harness = Harness::new().await;
    let main = &harness.workspace;
    initialize_git_repository(main);
    let git = |cwd: &std::path::Path, args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .current_dir(cwd)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    };
    let subdir = main.join("src");
    std::fs::create_dir(&subdir).unwrap();
    std::fs::write(subdir.join("live.txt"), "before").unwrap();
    git(main, &["add", "src"]);
    git(main, &["commit", "-qm", "base"]);
    let mut start = harness.request("source");
    start.cwd = subdir.to_string_lossy().into_owned();
    start.worktree = Some(true);
    let source = harness.client.start(&start).await.unwrap();
    let source = harness.finished(&source.id).await;
    let path = PathBuf::from(source.worktree_path.as_ref().unwrap());
    let cwd = path.join("src");
    std::fs::write(cwd.join("committed.txt"), "committed body").unwrap();
    git(&cwd, &["add", "committed.txt"]);
    git(&cwd, &["commit", "-qm", "feature"]);
    std::fs::write(cwd.join("live.txt"), "changed body").unwrap();
    std::fs::write(path.join("README.md"), "outside").unwrap();
    std::fs::write(path.join("outside.txt"), "private").unwrap();
    for i in 0..40 {
        std::fs::write(cwd.join(format!("change-{i:02}.txt")), "body").unwrap();
    }
    let mut request = review(&source);
    request.include_changes = Some(true);
    handoff(&harness, &request).await;
    let args = fixture_arguments(&cwd);
    let sent = args.last().unwrap();
    let context: Value = serde_json::from_str(sent.lines().nth(1).unwrap()).unwrap();
    assert!(context.get("source_state").is_none());
    let changes = &context["live_workspace_changes"];
    assert_ne!(changes["base"], changes["head"]);
    assert_eq!(changes["truncated"], true);
    let names = changes["paths_relative_to_cwd"].as_array().unwrap();
    assert_eq!(names.len(), 32);
    assert!(names.contains(&json!("committed.txt")));
    assert!(names.contains(&json!("live.txt")));
    assert!(names.contains(&json!("change-00.txt")));
    for excluded in ["src/", "README.md", "outside.txt", "body", "change-39.txt"] {
        assert!(!sent.contains(excluded));
    }
    harness.close().await;
}

#[tokio::test]
async fn shared_worktree_keeps_its_owner_and_cannot_be_cleaned_during_a_borrowed_turn() {
    let harness = Harness::new().await;
    initialize_git_repository(&harness.workspace);
    let client = &harness.client;
    let mut settings = client.settings().await.unwrap();
    settings.default_worktree = true;
    settings.clis[0].permission = PermissionMode::AllowEdits;
    client.save_settings(&settings).await.unwrap();
    let owner = start(&harness, "private goal").await;
    let path = std::path::Path::new(owner.worktree_path.as_deref().unwrap());
    std::fs::write(path.join("review.txt"), "content not shared").unwrap();
    std::fs::write(harness.workspace.join("original.txt"), "other").unwrap();
    let mut request = review(&owner);
    request.include_changes = Some(true);
    let borrowed = handoff(&harness, &request).await;
    assert_eq!(borrowed.worktree_path, owner.worktree_path);
    assert_eq!(borrowed.worktree_branch, owner.worktree_branch);
    assert_eq!(borrowed.cwd, owner.cwd);
    assert_eq!(
        borrowed.borrowed_worktree_owner(),
        Some(owner.session_id.as_str())
    );
    let args = fixture_arguments(path);
    let sent = args.last().unwrap();
    assert!(sent.contains("review.txt"));
    for excluded in [
        "content not shared",
        "original.txt",
        "private goal",
        "fixture ready",
    ] {
        assert!(!sent.contains(excluded));
    }
    let cleanup = CleanupWorktreeRequest {
        force: Some(true),
        delete_branch: Some(true),
    };
    let status = client.session_worktree(&borrowed.session_id).await.unwrap();
    assert!(status.exists && status.cleanup_blocked.is_some());
    assert_eq!(
        client
            .cleanup_session_worktree(&borrowed.session_id, &cleanup)
            .await
            .unwrap_err()
            .code,
        "worktree_not_owner"
    );

    let mut again = review(&borrowed);
    again.cli_id = Some(CliId::Codex);
    again.prompt = "sleep".into();
    let active = client.handoff(&again).await.unwrap();
    wait_until_running(client, &active.id).await;
    assert_eq!(
        active.borrowed_worktree_owner(),
        Some(owner.session_id.as_str())
    );
    assert_eq!(
        client
            .cleanup_session_worktree(&owner.session_id, &cleanup)
            .await
            .unwrap_err()
            .code,
        "session_busy"
    );
    let writer = client
        .resume(&harness.continuation(&owner.id, "continue"))
        .await
        .unwrap();
    assert_eq!(writer.state, TaskState::Queued);
    client.cancel(&active.id).await.unwrap();
    harness.finished(&active.id).await;
    assert_eq!(
        harness.finished(&writer.id).await.state,
        TaskState::Succeeded
    );
    client
        .cleanup_session_worktree(&owner.session_id, &cleanup)
        .await
        .unwrap();
    assert!(!path.exists());
    assert_eq!(
        client
            .resume(&harness.continuation(&borrowed.id, "continue"))
            .await
            .unwrap_err()
            .code,
        "worktree_missing"
    );
    let mut fallback = review(&borrowed);
    rejected(client, &fallback, "worktree_missing").await;
    fallback.workspace = Some(HandoffWorkspace::Original);
    fallback.include_changes = Some(true);
    rejected(client, &fallback, "invalid_request").await;
    fallback.include_changes = None;
    fallback.include_output = Some(true);
    let original = handoff(&harness, &fallback).await;
    assert!(original.worktree_path.is_none());
    assert!(original.borrowed_worktree_owner().is_none());
    assert!(
        fixture_arguments(&harness.workspace)
            .last()
            .unwrap()
            .contains("fixture ready")
    );
    harness.close().await;
}
