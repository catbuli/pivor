use super::*;

#[tokio::test]
async fn task_diff_reads_worktree_instead_of_original_workspace() {
    let harness = Harness::new().await;
    initialize_git_repository(&harness.workspace);
    let mut settings = harness.client.settings().await.unwrap();
    settings.clis[0].permission = PermissionMode::AllowEdits;
    harness.client.save_settings(&settings).await.unwrap();
    let mut request = harness.request("hello");
    request.worktree = Some(true);
    let task = harness.client.start(&request).await.unwrap();
    let task = harness.finished(&task.id).await;
    let worktree = std::path::Path::new(task.worktree_path.as_deref().unwrap());
    assert_eq!(task.execution_cwd, task.worktree_path);
    std::fs::write(worktree.join("README.md"), "worktree content\n").unwrap();
    std::fs::write(worktree.join("new.txt"), "new in worktree\n").unwrap();
    std::fs::write(harness.workspace.join("original-only.txt"), "original\n").unwrap();
    let summary = harness.client.task_diff(&task.id).await.unwrap();
    assert!(summary.available, "{:?}", summary.detail);
    assert_eq!(summary.branch, task.worktree_branch);
    assert!(summary.files.iter().any(|file| file.path == "README.md"
        && file.status == "M"
        && file.additions == 1
        && file.deletions == 1));
    assert!(
        summary
            .files
            .iter()
            .any(|file| file.path == "new.txt" && file.status == "?" && file.additions == 1)
    );
    assert!(
        !summary
            .files
            .iter()
            .any(|file| file.path == "original-only.txt")
    );
    assert!(summary.diff.contains("-fixture\n+worktree content\n"));
    assert!(summary.diff.contains("+new in worktree\n"));
    std::fs::remove_dir_all(worktree).unwrap();
    let missing = harness.client.task_diff(&task.id).await.unwrap();
    assert!(!missing.available);
    assert!(missing.detail.unwrap().contains("worktree was removed"));
    harness.close().await;
}

#[tokio::test]
async fn worktree_tasks_run_in_parallel_resume_in_place_and_remain_listed_by_original_cwd() {
    let harness = Harness::new().await;
    let repository = harness.dir.path().join("repository");
    initialize_git_repository(&repository);
    let repository = std::fs::canonicalize(&repository).unwrap();
    let mut settings = harness.client.settings().await.unwrap();
    settings.max_concurrent_tasks = 2;
    settings.restrict_workspaces = false;
    settings.clis[0].permission = PermissionMode::AllowEdits;
    harness.client.save_settings(&settings).await.unwrap();

    let mut first_request = harness.request("sleep");
    first_request.cwd = repository.to_string_lossy().into_owned();
    first_request.worktree = Some(true);
    first_request.idempotency_key = Some("first-worktree".into());
    let first = harness.client.start(&first_request).await.unwrap();
    assert_eq!(
        harness.client.start(&first_request).await.unwrap().id,
        first.id
    );
    let mut conflicting_request = first_request.clone();
    conflicting_request.worktree = Some(false);
    assert_eq!(
        harness
            .client
            .start(&conflicting_request)
            .await
            .unwrap_err()
            .code,
        "idempotency_conflict"
    );
    let mut second_request = first_request.clone();
    second_request.idempotency_key = Some("second-worktree".into());
    let second = harness.client.start(&second_request).await.unwrap();
    wait_until_running(&harness.client, &first.id).await;
    wait_until_running(&harness.client, &second.id).await;
    assert_ne!(first.worktree_path, second.worktree_path);
    assert_ne!(first.worktree_branch, second.worktree_branch);
    assert_eq!(first.cwd, repository.to_string_lossy());
    assert_eq!(second.cwd, repository.to_string_lossy());
    let sessions = harness
        .client
        .sessions(&ListSessionsRequest {
            cwd: Some(repository.to_string_lossy().into_owned()),
            page: None,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(sessions.sessions.len(), 2);

    harness.client.cancel(&first.id).await.unwrap();
    harness.client.cancel(&second.id).await.unwrap();
    let first = harness.finished(&first.id).await;
    harness.finished(&second.id).await;
    let resumed = harness
        .client
        .resume(&harness.continuation(&first.id, "recall"))
        .await
        .unwrap();
    assert_eq!(resumed.worktree_path, first.worktree_path);
    assert_eq!(resumed.worktree_branch, first.worktree_branch);
    assert_eq!(
        harness.finished(&resumed.id).await.state,
        TaskState::Succeeded
    );
    std::fs::remove_dir_all(resumed.worktree_path.as_deref().unwrap()).unwrap();
    assert_eq!(
        harness
            .client
            .resume(&harness.continuation(&resumed.id, "recall"))
            .await
            .unwrap_err()
            .code,
        "worktree_missing"
    );
    harness.close().await;
}

#[tokio::test]
async fn worktree_rejects_non_git_directories_and_history_cleanup_removes_worktrees() {
    let harness = Harness::new().await;
    let mut settings = harness.client.settings().await.unwrap();
    settings.restrict_workspaces = false;
    settings.clis[0].permission = PermissionMode::AllowEdits;
    harness.client.save_settings(&settings).await.unwrap();

    let mut invalid_request = harness.request("fixture");
    invalid_request.worktree = Some(true);
    assert_eq!(
        harness
            .client
            .start(&invalid_request)
            .await
            .unwrap_err()
            .code,
        "invalid_worktree"
    );

    let repository = harness.dir.path().join("repository-cleanup");
    initialize_git_repository(&repository);
    let mut request = harness.request("fixture");
    request.cwd = repository.to_string_lossy().into_owned();
    request.worktree = Some(true);
    let task = harness.client.start(&request).await.unwrap();
    let finished = harness.finished(&task.id).await;
    let worktree_path = finished.worktree_path.unwrap();
    assert!(std::path::Path::new(&worktree_path).is_dir());
    let skipped_preview = harness
        .client
        .preview_history_cleanup(&PreviewHistoryCleanupRequest { older_than_days: 0 })
        .await
        .unwrap();
    assert_eq!(skipped_preview.task_count, 0);
    harness
        .client
        .cleanup_history(&CleanupHistoryRequest {
            before: skipped_preview.before,
        })
        .await
        .unwrap();
    assert!(std::path::Path::new(&worktree_path).is_dir());
    assert_eq!(
        harness
            .client
            .cleanup_session_worktree(&finished.session_id, &CleanupWorktreeRequest::default())
            .await
            .unwrap_err()
            .code,
        "worktree_dirty"
    );
    harness
        .client
        .cleanup_session_worktree(
            &finished.session_id,
            &CleanupWorktreeRequest {
                force: Some(true),
                delete_branch: Some(true),
            },
        )
        .await
        .unwrap();
    assert!(!std::path::Path::new(&worktree_path).exists());
    let preview = wait_for_cleanup_preview(&harness.client, 1).await;
    let cleaned = harness
        .client
        .cleanup_history(&CleanupHistoryRequest {
            before: preview.before,
        })
        .await
        .unwrap();
    assert_eq!(cleaned.removed_tasks, 1);
    harness.close().await;
}

#[tokio::test]
async fn default_worktree_is_used_for_writable_git_tasks_and_can_be_overridden() {
    let harness = Harness::new().await;
    let repository = harness.dir.path().join("default-worktree-repository");
    initialize_git_repository(&repository);
    let repository = std::fs::canonicalize(&repository).unwrap();
    let plain_directory = harness.dir.path().join("plain-directory");
    std::fs::create_dir(&plain_directory).unwrap();
    let mut settings = harness.client.settings().await.unwrap();
    settings.max_concurrent_tasks = 2;
    settings.restrict_workspaces = false;
    settings.default_worktree = true;
    settings.clis[0].permission = PermissionMode::AllowEdits;
    harness.client.save_settings(&settings).await.unwrap();

    let mut first_request = harness.request("sleep");
    first_request.cwd = repository.to_string_lossy().into_owned();
    first_request.idempotency_key = Some("default-worktree-first".into());
    let first = harness.client.start(&first_request).await.unwrap();
    let mut second_request = first_request.clone();
    second_request.idempotency_key = Some("default-worktree-second".into());
    let second = harness.client.start(&second_request).await.unwrap();
    wait_until_running(&harness.client, &first.id).await;
    wait_until_running(&harness.client, &second.id).await;
    assert!(first.worktree_path.is_some());
    assert!(second.worktree_path.is_some());
    assert_ne!(first.worktree_path, second.worktree_path);
    harness.client.cancel(&first.id).await.unwrap();
    harness.client.cancel(&second.id).await.unwrap();
    harness.finished(&first.id).await;
    harness.finished(&second.id).await;

    let mut read_only_request = harness.request("fixture");
    read_only_request.cwd = repository.to_string_lossy().into_owned();
    read_only_request.permission = Some(PermissionMode::ReadOnly);
    let read_only = harness.client.start(&read_only_request).await.unwrap();
    assert!(
        harness
            .finished(&read_only.id)
            .await
            .worktree_path
            .is_none()
    );

    let mut plain_request = harness.request("fixture");
    plain_request.cwd = plain_directory.to_string_lossy().into_owned();
    let plain = harness.client.start(&plain_request).await.unwrap();
    assert!(harness.finished(&plain.id).await.worktree_path.is_none());

    let mut disabled_request = harness.request("fixture");
    disabled_request.cwd = repository.to_string_lossy().into_owned();
    disabled_request.worktree = Some(false);
    let disabled = harness.client.start(&disabled_request).await.unwrap();
    assert!(harness.finished(&disabled.id).await.worktree_path.is_none());
    harness.close().await;
}
