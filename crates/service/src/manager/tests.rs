use super::*;
use std::{collections::BTreeSet, fs, os::unix::fs::PermissionsExt, path::Path};
use tokio::sync::{mpsc, oneshot};

struct Fixture {
    directory: tempfile::TempDir,
    manager: TaskManager,
}

impl Fixture {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let data_dir = directory.path().canonicalize().unwrap();
        fs::create_dir(data_dir.join("logs")).unwrap();
        let executable = data_dir.join("fixture-cli");
        fs::write(
            &executable,
            r#"#!/bin/sh
if [ "$1" = "--version" ]; then
    printf '%s\n' 'codex 1.0.0'
    exit 0
fi
printf '%s\n' ran >> executions
printf '%s\n' '{"type":"thread.started","thread_id":"native-session"}' \
    '{"type":"item.completed","item":{"type":"agent_message","text":"fixture answer"}}' \
    '{"type":"turn.completed"}'
"#,
        )
        .unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let store = Store::open(&data_dir.join("pivor.sqlite3")).await.unwrap();
        let mut settings = Settings {
            max_concurrent_tasks: 1,
            ..Settings::default()
        };
        let codex = settings
            .clis
            .iter_mut()
            .find(|cli| cli.id == CliId::Codex)
            .unwrap();
        codex.executable = executable.to_str().unwrap().into();
        codex.enabled = true;
        store.save_settings(settings).await.unwrap();
        let manager = TaskManager::new(
            store,
            data_dir.clone(),
            Arc::new(ServiceLog::new(data_dir)),
            pivor_core::ServiceOrigin::Cli,
        );
        Self { directory, manager }
    }

    fn request(&self, prompt: &str) -> StartTaskRequest {
        StartTaskRequest {
            cli_id: Some(CliId::Codex),
            agent_id: None,
            cwd: self.directory.path().to_str().unwrap().into(),
            worktree: None,
            prompt: prompt.into(),
            files: None,
            output_schema: None,
            idempotency_key: None,
            timeout_secs: Some(5),
            model: None,
            reasoning_effort: None,
            permission: None,
            caller: None,
        }
    }

    async fn wait_until_idle(&self) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while self.manager.active_count().await > 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }

    fn gate(&self, ready: &str, release: &str) -> String {
        format!(
            "touch '{}'\nwhile [ ! -f '{}' ]; do sleep 0.01; done\n",
            self.directory.path().join(ready).display(),
            self.directory.path().join(release).display(),
        )
    }

    fn slow_startup(&self) {
        let path = self.directory.path().join("fixture-cli");
        let original = fs::read_to_string(&path).unwrap();
        fs::write(
            path,
            original.replacen(
                "if [ \"$1\" = \"--version\" ]; then\n",
                &format!(
                    "if [ \"$1\" = \"--version\" ]; then\n{}",
                    self.gate("startup-ready", "release-startup")
                ),
                1,
            ),
        )
        .unwrap();
    }

    fn before_output(&self, script: &str) {
        let path = self.directory.path().join("fixture-cli");
        let original = fs::read_to_string(&path).unwrap();
        let start = "printf '%s\\n' ran >> executions";
        fs::write(
            path,
            original.replacen(start, &format!("{script}\n{start}"), 1),
        )
        .unwrap();
    }

    async fn wait_for(&self, marker: &str) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while !self.directory.path().join(marker).exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn summary_activity_is_scoped_but_shutdown_checks_every_active_task() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    let started = manager
        .start(fixture.request("ordinary turn"))
        .await
        .unwrap();
    let mut summary = manager.wait(&started.id, 5, None).await.unwrap();
    fixture.wait_until_idle().await;
    let reviewed = manager.active_tasks().await;
    summary.id = uuid::Uuid::new_v4().to_string();
    summary.kind = TaskKind::ContextSummary;
    summary.state = TaskState::Queued;
    let id = summary.id.clone();
    let (decisions, _) = tokio::sync::mpsc::channel(1);
    let active = Arc::new(Active {
        decisions,
        validator: None,
        record: Mutex::new(summary),
        cancel: CancellationToken::new(),
        prerequisite: None,
        changed: Notify::new(),
        persistence_failed: AtomicBool::new(false),
    });
    manager
        .0
        .active
        .lock()
        .await
        .insert(id.clone(), active.clone());

    assert_eq!(manager.active_count().await, 1);
    let current = manager.active_tasks().await;
    assert_eq!(current[0].id, id);
    assert_eq!(
        manager.tasks(TaskKind::Standard).await.unwrap()[0].id,
        started.id
    );
    assert_eq!(
        manager.tasks(TaskKind::ContextSummary).await.unwrap()[0].id,
        id
    );
    assert_eq!(
        manager.task_activity(TaskKind::Standard).await.unwrap()[0].id,
        started.id
    );
    assert_eq!(
        manager
            .task_activity(TaskKind::ContextSummary)
            .await
            .unwrap()[0]
            .kind,
        TaskKind::ContextSummary
    );
    assert_eq!(
        manager
            .cancel(&id, Some(TaskKind::Standard))
            .await
            .unwrap_err()
            .code,
        "unsupported_task_kind"
    );
    assert!(!active.cancel.is_cancelled());
    assert_eq!(
        manager
            .wait(&id, 50, Some(TaskKind::Standard))
            .await
            .unwrap_err()
            .code,
        "unsupported_task_kind"
    );
    assert_eq!(
        manager
            .prepare_shutdown(reviewed.into_iter().map(|task| task.id).collect())
            .await
            .unwrap_err()
            .code,
        "service_tasks_changed"
    );
    manager
        .prepare_shutdown(current.into_iter().map(|task| task.id).collect())
        .await
        .unwrap();
    manager.0.active.lock().await.remove(&id);
    manager.shutdown().await;
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let dir = crate::ipc::ipc_dir(self.directory.path());
        let _ = fs::remove_dir_all(&dir).or_else(|_| fs::remove_file(dir));
    }
}

#[tokio::test]
async fn combined_input_is_checked_before_worktree_preparation_and_enqueue() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    let mut settings = manager.settings().await.unwrap();
    let agent_id = AgentId("agt_review".into());
    let instructions = "先检查引用文件。";
    settings.agents.push(AgentConfig {
        id: agent_id.clone(),
        name: "Reviewer".into(),
        cli_id: CliId::Codex,
        enabled: true,
        description: None,
        model: None,
        reasoning_effort: None,
        permission: None,
        worktree: None,
        instructions: Some(instructions.into()),
    });
    manager.save_settings(settings).await.unwrap();
    let file = "参考.txt";
    fs::write(fixture.directory.path().join(file), "reference").unwrap();
    let mut request = StartTaskRequest {
        cli_id: None,
        agent_id: Some(agent_id),
        files: Some(vec![file.into()]),
        worktree: Some(true),
        ..fixture.request(&"审".repeat(20_000))
    };
    let mut combined = request.clone();
    inputs::attach_references(&mut combined, Some(instructions), None).unwrap();
    request
        .prompt
        .push_str(&"a".repeat(MAX_OUTPUT_BYTES - combined.prompt.len()));
    request.prompt.push('x');
    let error = manager.start(request.clone()).await.unwrap_err();
    assert_eq!(error.code, "invalid_request");
    assert!(error.message.contains("combined task input exceeds 64 KiB"));
    assert!(manager.tasks(TaskKind::Standard).await.unwrap().is_empty());

    request.prompt.pop();
    request.worktree = None;
    let task = manager.start(request).await.unwrap();
    fixture.wait_until_idle().await;
    assert_eq!(
        manager.task(&task.id).await.unwrap().state,
        TaskState::Succeeded
    );
}

#[tokio::test]
async fn resolved_file_references_are_checked_before_enqueue() {
    let fixture = Fixture::new().await;
    let directory = fixture.directory.path();
    fs::write(directory.join("longer-name.txt"), "reference").unwrap();
    std::os::unix::fs::symlink("longer-name.txt", directory.join("ref")).unwrap();
    let mut request = StartTaskRequest {
        files: Some(vec!["ref".into()]),
        ..fixture.request("Review")
    };
    let mut combined = request.clone();
    inputs::attach_references(&mut combined, None, None).unwrap();
    request
        .prompt
        .push_str(&"a".repeat(MAX_OUTPUT_BYTES - combined.prompt.len()));
    let error = fixture.manager.start(request).await.unwrap_err();
    assert_eq!(error.code, "invalid_request");
    assert!(error.message.contains("combined task input exceeds 64 KiB"));
    assert!(
        fixture
            .manager
            .tasks(TaskKind::Standard)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn cli_login_excludes_parallel_authorization_and_discards_cli_diagnostics() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    let executable = fixture
        .directory
        .path()
        .join("ZCode.app/Contents/Resources/glm/zcode.cjs");
    fs::create_dir_all(executable.parent().unwrap()).unwrap();
    fs::write(
        &executable,
        format!(
            "#!/bin/sh\n{}printf 'private authorization URL' >&2\nexit 1\n",
            fixture.gate("login-ready", "release-login")
        ),
    )
    .unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    let request = CliLoginRequest {
        cli_id: CliId::Zcode,
        provider: Some("bigmodel".into()),
        resolved_path: executable.to_string_lossy().into_owned(),
    };
    let mut settings = manager.settings().await.unwrap();
    settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Zcode)
        .unwrap()
        .executable = request.resolved_path.clone();
    manager.save_settings(settings).await.unwrap();
    let login = tokio::spawn({
        let manager = manager.clone();
        let request = request.clone();
        async move { manager.cli_login(request).await }
    });
    fixture.wait_for("login-ready").await;
    let mut other = request.clone();
    other.provider = Some("zai".into());
    assert_eq!(
        manager.cli_login(other).await.unwrap_err().code,
        "cli_login_busy"
    );
    let account_request = CliAccountRequest {
        cli_id: request.cli_id,
        resolved_path: request.resolved_path.clone(),
    };
    assert_eq!(
        manager
            .cli_logout(account_request.clone())
            .await
            .unwrap_err()
            .code,
        "cli_login_busy"
    );
    fs::write(fixture.directory.path().join("release-login"), "").unwrap();
    let failure = login.await.unwrap().unwrap_err();
    assert_eq!(failure.code, "cli_login_failed");
    assert!(!failure.message.contains("private"));
    fs::write(
        &executable,
        "#!/bin/sh\nprintf 'Authorization timed out. Please retry login.' >&2\nexit 1\n",
    )
    .unwrap();
    assert_eq!(
        manager.cli_login(request.clone()).await.unwrap_err().code,
        "cli_login_timeout"
    );
    fs::write(
        &executable,
        "#!/bin/sh\nprintf '%s\\n' 'private authorization URL' 'Error: Login succeeded but updating ZCode config failed.' >&2\nexit 1\n",
    )
    .unwrap();
    let failure = manager.cli_login(request).await.unwrap_err();
    assert_eq!(failure.code, "cli_login_model_update_failed");
    assert!(!failure.message.contains("private"));
    assert_eq!(
        manager
            .cli_logout(account_request.clone())
            .await
            .unwrap_err()
            .code,
        "cli_logout_failed"
    );
    fs::write(
        &executable,
        "#!/bin/sh\n[ \"$1\" = logout ] && [ \"$2\" = --json ] || exit 1\nprintf '%s\\n' '{\"status\":\"logged_out\",\"credentialsPath\":\"private\"}'\n",
    )
    .unwrap();
    manager.cli_logout(account_request).await.unwrap();
}

#[tokio::test]
async fn slow_preflight_allows_settings_save_and_rejects_the_stale_configuration() {
    let fixture = Fixture::new().await;
    fixture.slow_startup();
    let request = fixture.request("stale configuration");
    let submission = tokio::spawn({
        let manager = fixture.manager.clone();
        async move { manager.start(request).await }
    });
    fixture.wait_for("startup-ready").await;
    let mut settings = fixture.manager.settings().await.unwrap();
    settings.clis[0].permission = PermissionMode::AllowEdits;
    tokio::time::timeout(
        Duration::from_secs(1),
        fixture.manager.save_settings(settings),
    )
    .await
    .unwrap()
    .unwrap();
    fs::write(fixture.directory.path().join("release-startup"), "").unwrap();
    assert_eq!(
        submission.await.unwrap().unwrap_err().code,
        "settings_changed"
    );
    assert!(fixture.manager.0.store.task_ids().await.unwrap().is_empty());
    assert!(!fixture.directory.path().join("executions").exists());
}

#[tokio::test]
async fn shutdown_interrupts_slow_preflight_without_accepting_a_task() {
    let fixture = Fixture::new().await;
    fixture.slow_startup();
    let request = fixture.request("shutdown during preflight");
    let submission = tokio::spawn({
        let manager = fixture.manager.clone();
        async move { manager.start(request).await }
    });
    fixture.wait_for("startup-ready").await;
    tokio::time::timeout(
        Duration::from_secs(1),
        fixture.manager.prepare_shutdown(vec![]),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), submission)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err()
            .code,
        "service_stopping"
    );
    fixture.manager.shutdown().await;
    assert!(fixture.manager.0.store.task_ids().await.unwrap().is_empty());
}

#[tokio::test]
async fn slow_worktree_preparation_allows_settings_save_and_is_drained_on_shutdown() {
    let fixture = Fixture::new().await;
    let repository = fixture.directory.path().join("repository");
    fs::create_dir(&repository).unwrap();
    let git = crate::git::Git::new(&repository);
    git.output(["init"]).unwrap();
    git.output([
        "-c",
        "user.name=Pivor Test",
        "-c",
        "user.email=test@example.com",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--allow-empty",
        "-m",
        "Fixture",
    ])
    .unwrap();
    let hook = repository.join(".git/hooks/post-checkout");
    fs::write(
        &hook,
        format!(
            "#!/bin/sh\n{}",
            fixture.gate("worktree-ready", "release-worktree")
        ),
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o700)).unwrap();
    let request = StartTaskRequest {
        cwd: repository.to_string_lossy().into_owned(),
        worktree: Some(true),
        ..fixture.request("shutdown during worktree preparation")
    };
    let submission = tokio::spawn({
        let manager = fixture.manager.clone();
        async move { manager.start(request).await }
    });
    fixture.wait_for("worktree-ready").await;
    let mut settings = fixture.manager.settings().await.unwrap();
    settings.max_concurrent_tasks = 2;
    tokio::time::timeout(
        Duration::from_secs(1),
        fixture.manager.save_settings(settings),
    )
    .await
    .unwrap()
    .unwrap();
    tokio::time::timeout(
        Duration::from_secs(1),
        fixture.manager.prepare_shutdown(vec![]),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        submission.await.unwrap().unwrap_err().code,
        "service_stopping"
    );
    let mut shutdown = tokio::spawn({
        let manager = fixture.manager.clone();
        async move { manager.shutdown().await }
    });
    assert!(
        tokio::time::timeout(Duration::from_millis(50), &mut shutdown)
            .await
            .is_err()
    );
    fs::write(fixture.directory.path().join("release-worktree"), "").unwrap();
    tokio::time::timeout(Duration::from_secs(5), shutdown)
        .await
        .unwrap()
        .unwrap();
    assert!(fixture.manager.0.store.task_ids().await.unwrap().is_empty());
    assert_eq!(
        fs::read_dir(fixture.directory.path().join("worktrees"))
            .unwrap()
            .count(),
        0
    );
    assert!(
        git.output(["branch", "--list", "pivor/*"])
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn concurrent_continuations_with_different_keys_accept_only_one_new_turn() {
    let fixture = Fixture::new().await;
    let first = fixture
        .manager
        .start(fixture.request("first"))
        .await
        .unwrap();
    fixture.wait_until_idle().await;
    let make_request = |key| {
        serde_json::from_value::<ResumeTaskRequest>(serde_json::json!({
            "task_id": first.id, "prompt": "next", "idempotency_key": key, "timeout_secs": 5,
        }))
        .unwrap()
    };
    let left = make_request("left");
    let right = make_request("right");
    let (left, right) = tokio::join!(fixture.manager.resume(left), fixture.manager.resume(right));
    let (accepted, rejected) = match (left, right) {
        (Ok(task), Err(error)) | (Err(error), Ok(task)) => (task, error),
        result => panic!("Expected one accepted continuation: {result:?}"),
    };
    assert!(matches!(
        rejected.code.as_str(),
        "session_busy" | "session_advanced"
    ));
    assert_eq!(accepted.parent_task_id.as_deref(), Some(first.id.as_str()));
    fixture.wait_until_idle().await;
    assert_eq!(fixture.manager.0.store.task_ids().await.unwrap().len(), 2);
}

#[tokio::test]
async fn saving_incomplete_cli_sets_is_rejected_without_mutating_settings() {
    let fixture = Fixture::new().await;
    let original = fixture.manager.settings().await.unwrap();
    for count in [3, 4, 5] {
        let mut incomplete = original.clone();
        incomplete.clis.truncate(count);
        assert_eq!(
            fixture
                .manager
                .save_settings(incomplete)
                .await
                .unwrap_err()
                .code,
            "invalid_settings"
        );
        assert_eq!(
            serde_json::to_value(fixture.manager.settings().await.unwrap()).unwrap(),
            serde_json::to_value(&original).unwrap()
        );
    }
}

#[tokio::test]
async fn dropping_submission_after_insert_registers_and_runs_once_on_same_key_retry() {
    let fixture = Fixture::new().await;
    let repository = fixture.directory.path().join("repository");
    fs::create_dir(&repository).unwrap();
    let git = crate::git::Git::new(&repository);
    git.output(["init"]).unwrap();
    git.output([
        "-c",
        "user.name=Pivor Test",
        "-c",
        "user.email=test@example.com",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--allow-empty",
        "-m",
        "Fixture",
    ])
    .unwrap();
    let request = StartTaskRequest {
        cwd: repository.to_str().unwrap().into(),
        worktree: Some(true),
        idempotency_key: Some("same-key".into()),
        ..fixture.request("run once")
    };
    let manager = &fixture.manager;
    let scheduler = manager.0.scheduler.lock().await;
    let mut submission = tokio::spawn({
        let manager = manager.clone();
        let request = request.clone();
        async move { manager.start(request).await }
    });
    let registered = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(id) = manager.0.active.lock().await.keys().next().cloned() {
                break id;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    let id = tokio::select! {
        id = registered => id.unwrap(),
        result = &mut submission => panic!("Submission returned before registration: {result:?}"),
    };
    let queued = manager.0.store.task(id.clone()).await.unwrap();
    assert_eq!(queued.state, TaskState::Queued);
    let worktree = Path::new(queued.worktree_path.as_deref().unwrap());
    assert!(worktree.is_dir());
    assert!(scheduler.position(&id).is_none());
    submission.abort();
    assert!(submission.await.unwrap_err().is_cancelled());
    assert!(manager.0.starts.try_lock().is_err());
    drop(scheduler);

    let retried = tokio::time::timeout(Duration::from_secs(5), manager.start(request))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retried.id, id);
    assert_eq!(
        manager.wait(&id, 5, None).await.unwrap().state,
        TaskState::Succeeded
    );
    fixture.wait_until_idle().await;
    assert_eq!(manager.0.store.task_ids().await.unwrap().len(), 1);
    assert_eq!(
        fs::read_to_string(worktree.join("executions")).unwrap(),
        "ran\n"
    );
    let worktrees = git.output(["worktree", "list", "--porcelain"]).unwrap();
    assert_eq!(
        String::from_utf8(worktrees)
            .unwrap()
            .lines()
            .filter(|line| line.starts_with("worktree "))
            .count(),
        2
    );
}

#[tokio::test]
async fn failed_terminal_write_retains_snapshot_and_releases_scheduler_slot() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    let mut updates = manager.subscribe();
    rusqlite::Connection::open(fixture.directory.path().join("pivor.sqlite3"))
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER reject_terminal_update BEFORE UPDATE ON tasks
            WHEN json_extract(NEW.data, '$.prompt') = 'reject terminal write'
            AND json_extract(NEW.data, '$.state') IN ('succeeded','failed','cancelled','interrupted')
            BEGIN SELECT RAISE(ABORT, 'terminal write rejected'); END",
        )
        .unwrap();
    let request = StartTaskRequest {
        idempotency_key: Some("terminal-write-failure".into()),
        ..fixture.request("reject terminal write")
    };
    let task = manager.start(request.clone()).await.unwrap();
    let terminal = manager.wait(&task.id, 5, None).await.unwrap();
    assert_eq!(terminal.state, TaskState::Succeeded);
    assert_eq!(terminal.output, "fixture answer");
    fixture.wait_until_idle().await;
    assert_eq!(manager.active_count().await, 0);
    let mut finished_events = Vec::new();
    while let Ok(event) = updates.try_recv() {
        if event.task_id == task.id && event.state.is_terminal() {
            finished_events.push(event);
        }
    }
    assert_eq!(finished_events.len(), 1);
    let event = &finished_events[0];
    assert_eq!(event.task_id, task.id);
    assert_eq!(event.session_id, task.session_id);
    assert_eq!(event.state, TaskState::Succeeded);
    assert_eq!(event.kind, TaskKind::Standard);
    let done: serde_json::Value = serde_json::from_slice(
        &fs::read(crate::ipc::ipc_dir(&manager.0.data_dir).join(format!("{}.done", task.id)))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(done["state"], "succeeded");
    assert_eq!(done["output"], "fixture answer");
    assert_eq!(done["provider_session_id"], "native-session");
    assert!(
        manager.0.active.lock().await[&task.id]
            .persistence_failed
            .load(Ordering::Relaxed)
    );
    assert_eq!(
        manager.0.store.task(task.id.clone()).await.unwrap().state,
        TaskState::Running
    );
    assert_eq!(manager.task(&task.id).await.unwrap().state, terminal.state);
    assert_eq!(
        manager.tasks(TaskKind::Standard).await.unwrap()[0].state,
        terminal.state
    );
    assert!(!manager.0.active.lock().await.is_empty());
    assert!(manager.active_tasks().await.is_empty());
    let retried = manager.start(request).await.unwrap();
    assert_eq!(retried.dispatch_created, Some(false));
    assert_eq!((retried.id, retried.state), (task.id, terminal.state));
    let sessions = manager
        .sessions(ListSessionsRequest::default(), TaskKind::Standard)
        .await
        .unwrap();
    assert_eq!(sessions.sessions[0].state, terminal.state);
    let detail = manager
        .session(
            GetSessionRequest {
                session_id: task.session_id,
                limit: None,
                cursor: None,
            },
            TaskKind::Standard,
        )
        .await
        .unwrap();
    assert_eq!(detail.session.state, terminal.state);
    assert_eq!(detail.tasks[0].state, terminal.state);
    assert_eq!(detail.tasks[0].output_preview, terminal.output);

    let next = manager
        .start(fixture.request("persist normally"))
        .await
        .unwrap();
    assert_eq!(
        manager.wait(&next.id, 5, None).await.unwrap().state,
        TaskState::Succeeded
    );
    tokio::time::timeout(Duration::from_secs(5), manager.shutdown())
        .await
        .unwrap();
    assert_eq!(
        manager.0.store.task(next.id).await.unwrap().state,
        TaskState::Succeeded
    );
}

fn admission_repository(fixture: &Fixture) -> std::path::PathBuf {
    let repository = fixture.manager.0.data_dir.join("admission-repository");
    fs::create_dir(&repository).unwrap();
    let git = crate::git::Git::new(&repository);
    git.output(["init", "-q"]).unwrap();
    git.output([
        "-c",
        "user.name=Pivor Test",
        "-c",
        "user.email=test@example.com",
        "-c",
        "commit.gpgsign=false",
        "-c",
        "core.hooksPath=.git/no-hooks",
        "commit",
        "--allow-empty",
        "-qm",
        "Initial",
    ])
    .unwrap();
    repository
}

fn worktree_request(fixture: &Fixture, repo: &Path, key: &str) -> StartTaskRequest {
    StartTaskRequest {
        cwd: repo.to_str().unwrap().into(),
        worktree: Some(true),
        idempotency_key: Some(key.into()),
        ..fixture.request(key)
    }
}

type AdmissionArrival = (String, oneshot::Sender<()>);

async fn install_admission_gate(
    manager: &TaskManager,
    keys: &[&str],
) -> mpsc::UnboundedReceiver<AdmissionArrival> {
    let (ready, arrivals) = mpsc::unbounded_channel();
    *manager.0.admission_gate.lock().await = Some(super::submission::AdmissionGate {
        keys: keys.iter().map(|key| (*key).into()).collect(),
        ready,
    });
    arrivals
}

async fn admission_arrival(
    arrivals: &mut mpsc::UnboundedReceiver<AdmissionArrival>,
) -> AdmissionArrival {
    tokio::time::timeout(Duration::from_secs(10), arrivals.recv())
        .await
        .unwrap()
        .unwrap()
}

fn assert_worktree_registrations(fixture: &Fixture, repo: &Path, ids: &[&str]) {
    let git = crate::git::Git::new(repo);
    let managed = fixture.manager.0.data_dir.join("worktrees");
    let expected_paths: BTreeSet<_> = ids
        .iter()
        .map(|id| managed.join(id).display().to_string())
        .collect();
    let directories: BTreeSet<_> = fs::read_dir(&managed)
        .unwrap()
        .map(|entry| entry.unwrap().path().display().to_string())
        .collect();
    assert_eq!(directories, expected_paths);
    let listed =
        String::from_utf8(git.output(["worktree", "list", "--porcelain"]).unwrap()).unwrap();
    let listed: BTreeSet<_> = listed
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .collect();
    let mut expected = expected_paths;
    expected.insert(repo.display().to_string());
    assert_eq!(listed, expected.iter().map(String::as_str).collect());
    let branches = String::from_utf8(
        git.output(["branch", "--list", "--format=%(refname:short)", "pivor/*"])
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        branches
            .lines()
            .map(str::trim)
            .map(str::to_owned)
            .collect::<BTreeSet<_>>(),
        ids.iter()
            .map(|id| format!("pivor/{}", &id[..12]))
            .collect()
    );
}

#[tokio::test]
async fn prepared_worktrees_with_the_same_key_register_only_one_task() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    let repo = admission_repository(&fixture);
    let executions = manager.0.data_dir.join("admission-executions");
    fixture.before_output(&format!(
        "printf '%s\\n' \"$PIVOR_PARENT_TASK_ID\" >> '{}'",
        executions.display()
    ));
    let request = worktree_request(&fixture, &repo, "same-prepared-key");
    let mut arrivals = install_admission_gate(manager, &["same-prepared-key"]).await;
    let dispatch = async |request: StartTaskRequest| manager.start(request).await.unwrap();
    let release = async {
        let (left, release_left) = admission_arrival(&mut arrivals).await;
        let (right, release_right) = admission_arrival(&mut arrivals).await;
        assert_ne!(left, right);
        assert_worktree_registrations(&fixture, &repo, &[&left, &right]);
        release_left.send(()).unwrap();
        release_right.send(()).unwrap();
    };
    let (left, right, ()) = tokio::join!(
        dispatch(request.clone()),
        dispatch(request.clone()),
        release
    );
    *manager.0.admission_gate.lock().await = None;
    assert_eq!(left.id, right.id);
    assert_eq!(
        [left.dispatch_created, right.dispatch_created]
            .into_iter()
            .collect::<BTreeSet<_>>(),
        [Some(true), Some(false)].into_iter().collect()
    );
    assert_eq!(
        manager.0.store.task_ids().await.unwrap(),
        [left.id.clone()].into_iter().collect()
    );
    assert_eq!(
        manager.wait(&left.id, 5, None).await.unwrap().state,
        TaskState::Succeeded
    );
    fixture.wait_until_idle().await;
    assert_worktree_registrations(&fixture, &repo, &[&left.id]);
    let replay = manager.start(request).await.unwrap();
    assert_eq!(replay.id, left.id);
    assert_eq!(replay.dispatch_created, Some(false));
    fixture.wait_until_idle().await;
    assert_eq!(
        fs::read_to_string(executions).unwrap(),
        format!("{}\n", left.id)
    );
}

#[tokio::test]
async fn prepared_worktrees_compete_for_the_last_active_slot() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    let repo = admission_repository(&fixture);
    fixture.before_output(&fixture.gate("capacity-ready", "release-capacity"));
    let running = manager
        .start(StartTaskRequest {
            timeout_secs: Some(60),
            ..fixture.request("hold the only running slot")
        })
        .await
        .unwrap();
    fixture.wait_for("capacity-ready").await;
    tokio::time::timeout(Duration::from_secs(2), async {
        while manager.task(&running.id).await.unwrap().state != TaskState::Running {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let mut queued = Vec::new();
    for index in 0..30 {
        let task = manager
            .start(fixture.request(&format!("queued {index}")))
            .await
            .unwrap();
        assert_eq!(task.state, TaskState::Queued);
        queued.push(task.id);
    }
    assert_eq!(manager.active_count().await, 31);
    let keys = ["prepared-left", "prepared-right"];
    let mut arrivals = install_admission_gate(manager, &keys).await;
    let [left, right] = keys.map(|key| worktree_request(&fixture, &repo, key));
    let release = async {
        let (left, release_left) = admission_arrival(&mut arrivals).await;
        let (right, release_right) = admission_arrival(&mut arrivals).await;
        assert_ne!(left, right);
        assert_worktree_registrations(&fixture, &repo, &[&left, &right]);
        release_left.send(()).unwrap();
        release_right.send(()).unwrap();
        [left, right]
    };
    let (left_result, right_result, prepared) = tokio::join!(
        manager.start(left.clone()),
        manager.start(right.clone()),
        release
    );
    *manager.0.admission_gate.lock().await = None;
    let (winner, error, accepted, rejected) = match (left_result, right_result) {
        (Ok(task), Err(error)) => (task, error, left, right),
        (Err(error), Ok(task)) => (task, error, right, left),
        (left, right) => panic!("expected one acceptance, got {left:?} and {right:?}"),
    };
    assert_eq!(winner.dispatch_created, Some(true));
    assert_eq!(error.code, "queue_full");
    assert_eq!(manager.active_count().await, 32);
    assert!(prepared.contains(&winner.id));
    let records = manager.0.store.task_ids().await.unwrap();
    assert_eq!(records.len(), 32);
    assert!(
        prepared
            .iter()
            .filter(|id| **id != winner.id)
            .all(|id| !records.contains(id))
    );
    assert_worktree_registrations(&fixture, &repo, &[&winner.id]);
    let key = rejected.idempotency_key.clone().unwrap();
    let connection = rusqlite::Connection::open(manager.0.data_dir.join("pivor.sqlite3")).unwrap();
    let counts: (u32, u32) = connection.query_row(
        "SELECT (SELECT count(*) FROM tasks WHERE idempotency_key=?1), (SELECT count(*) FROM removed_task_keys WHERE key=?1)",
        [&key],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).unwrap();
    assert_eq!(counts, (0, 0));
    let replay = manager.start(accepted).await.unwrap();
    assert_eq!(
        (replay.id, replay.dispatch_created),
        (winner.id.clone(), Some(false))
    );
    manager.cancel(queued.last().unwrap(), None).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while manager.active_count().await == 32 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let retried = manager.start(rejected).await.unwrap();
    assert_eq!(retried.dispatch_created, Some(true));
    assert!(!prepared.contains(&retried.id));
    assert_worktree_registrations(&fixture, &repo, &[&winner.id, &retried.id]);
    tokio::time::timeout(Duration::from_secs(10), manager.shutdown())
        .await
        .unwrap();
}

#[tokio::test]
async fn rejected_borrowed_worktree_never_discards_the_owner() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    let repo = admission_repository(&fixture);
    let owner = manager
        .start(worktree_request(&fixture, &repo, "original-owner"))
        .await
        .unwrap();
    assert_eq!(
        manager.wait(&owner.id, 5, None).await.unwrap().state,
        TaskState::Succeeded
    );
    fixture.wait_until_idle().await;
    let before = manager.0.store.task(owner.id.clone()).await.unwrap();
    let request: HandoffTaskRequest = serde_json::from_value(serde_json::json!({
        "source_task_id": owner.id,
        "cli_id": "codex",
        "workspace": "source",
        "idempotency_key": "borrowed-rejected",
        "prompt": "borrow the owner worktree",
    }))
    .unwrap();
    let mut arrivals = install_admission_gate(manager, &["borrowed-rejected"]).await;
    let change_settings = async {
        let (_, release) = admission_arrival(&mut arrivals).await;
        let mut settings = manager.settings().await.unwrap();
        settings.max_concurrent_tasks += 1;
        manager.save_settings(settings).await.unwrap();
        assert_worktree_registrations(&fixture, &repo, &[&owner.id]);
        release.send(()).unwrap();
    };
    let (result, ()) = tokio::join!(manager.handoff(request), change_settings);
    assert_eq!(result.unwrap_err().code, "settings_changed");
    assert_worktree_registrations(&fixture, &repo, &[&owner.id]);
    assert_eq!(
        manager.0.store.task_ids().await.unwrap(),
        [owner.id.clone()].into_iter().collect()
    );
    let history = manager
        .session(
            GetSessionRequest {
                session_id: owner.session_id,
                limit: None,
                cursor: None,
            },
            TaskKind::Standard,
        )
        .await
        .unwrap();
    assert_eq!(history.session.latest_task_id, owner.id);
    assert_eq!(history.tasks.len(), 1);
    assert_eq!(
        serde_json::to_value(manager.0.store.task(owner.id).await.unwrap()).unwrap(),
        serde_json::to_value(before).unwrap()
    );
}

fn execution_gate<T>(
    prompt: &str,
) -> (
    super::execution::ExecutionGate<T>,
    oneshot::Receiver<String>,
    oneshot::Sender<T>,
) {
    let (ready, arrived) = oneshot::channel();
    let (release, released) = oneshot::channel();
    (
        super::execution::ExecutionGate {
            prompt: prompt.into(),
            ready,
            release: released,
        },
        arrived,
        release,
    )
}

async fn execution_arrival(arrived: oneshot::Receiver<String>, id: &str) {
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), arrived)
            .await
            .unwrap()
            .unwrap(),
        id
    );
}

fn settlement_database(fixture: &Fixture) -> rusqlite::Connection {
    let connection =
        rusqlite::Connection::open(fixture.manager.0.data_dir.join("pivor.sqlite3")).unwrap();
    connection.busy_timeout(Duration::from_secs(5)).unwrap();
    connection
}

fn process_rows(fixture: &Fixture) -> Vec<(String, crate::process::ProcessIdentity)> {
    settlement_database(fixture)
        .prepare("SELECT task_id,pid,pgid,started_at_us FROM task_processes ORDER BY task_id")
        .unwrap()
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                crate::process::ProcessIdentity {
                    pid: row.get(1)?,
                    pgid: row.get(2)?,
                    started_at_us: row
                        .get::<_, Option<i64>>(3)?
                        .map(|value| value.try_into().unwrap()),
                },
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[tokio::test]
async fn terminal_save_retries_after_the_first_attempt_fails() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    let prompt = "retry terminal storage";
    let db = settlement_database(&fixture);
    db.execute_batch(
        "CREATE TRIGGER reject_first_terminal BEFORE UPDATE ON tasks
         WHEN json_extract(NEW.data,'$.state')='succeeded'
         BEGIN SELECT RAISE(ABORT, 'first terminal attempt rejected'); END",
    )
    .unwrap();
    let (gate, arrived, release) = execution_gate(prompt);
    manager.0.execution_gates.lock().await.retry = Some(gate);
    let mut events = manager.subscribe();
    let task = manager.start(fixture.request(prompt)).await.unwrap();
    execution_arrival(arrived, &task.id).await;
    assert_eq!(
        manager.0.store.task(task.id.clone()).await.unwrap().state,
        TaskState::Running
    );
    assert!(
        !crate::ipc::ipc_dir(&manager.0.data_dir)
            .join(format!("{}.done", task.id))
            .exists()
    );
    assert!(process_rows(&fixture).iter().any(|(id, _)| id == &task.id));
    db.execute_batch("DROP TRIGGER reject_first_terminal")
        .unwrap();
    release.send(()).unwrap();
    assert_eq!(
        manager.wait(&task.id, 5, None).await.unwrap().state,
        TaskState::Succeeded
    );
    fixture.wait_until_idle().await;
    assert_eq!(
        manager.0.store.task(task.id.clone()).await.unwrap().state,
        TaskState::Succeeded
    );
    assert!(!manager.0.active.lock().await.contains_key(&task.id));
    assert!(process_rows(&fixture).is_empty());
    let mut terminal = Vec::new();
    while let Ok(event) = events.try_recv() {
        if event.task_id == task.id && event.state.is_terminal() {
            terminal.push(event.state);
        }
    }
    assert_eq!(terminal, [TaskState::Succeeded]);
}

#[tokio::test]
async fn terminal_save_falls_back_when_process_cleanup_transaction_fails() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    let prompt = "reject the process delete";
    let db = settlement_database(&fixture);
    db.execute_batch(
        "CREATE TRIGGER reject_process_delete BEFORE DELETE ON task_processes
         BEGIN SELECT RAISE(ABORT, 'fixture process deletion rejected'); END",
    )
    .unwrap();
    let (gate, arrived, release) = execution_gate(prompt);
    manager.0.execution_gates.lock().await.settlement = Some(gate);
    let task = manager.start(fixture.request(prompt)).await.unwrap();
    execution_arrival(arrived, &task.id).await;
    let identities = process_rows(&fixture);
    assert_eq!(identities.len(), 1);
    assert_eq!(identities[0].0, task.id);
    assert_eq!(
        manager.0.store.task(task.id.clone()).await.unwrap().state,
        TaskState::Running
    );
    release.send(true).unwrap();
    let finished = manager.wait(&task.id, 5, None).await.unwrap();
    fixture.wait_until_idle().await;
    assert_eq!(finished.state, TaskState::Succeeded);
    assert_eq!(
        manager.0.store.task(task.id.clone()).await.unwrap().state,
        TaskState::Succeeded
    );
    assert!(!manager.0.active.lock().await.contains_key(&task.id));
    assert_eq!(process_rows(&fixture), identities);
}

#[tokio::test]
async fn unconfirmed_cleanup_keeps_process_identity() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    let prompt = "unconfirmed cleanup";
    let (gate, arrived, release) = execution_gate(prompt);
    manager.0.execution_gates.lock().await.settlement = Some(gate);
    let task = manager.start(fixture.request(prompt)).await.unwrap();
    execution_arrival(arrived, &task.id).await;
    let identities = process_rows(&fixture);
    assert_eq!(identities.len(), 1);
    assert_eq!(identities[0].0, task.id);
    release.send(false).unwrap();
    let finished = manager.wait(&task.id, 5, None).await.unwrap();
    fixture.wait_until_idle().await;
    assert_eq!(finished.state, TaskState::Failed);
    assert_eq!(
        (finished.exit_code, finished.output.as_str()),
        (Some(0), "fixture answer")
    );
    assert!(
        finished
            .error
            .unwrap()
            .contains("fixture cleanup unconfirmed")
    );
    assert_eq!(process_rows(&fixture), identities);
    assert_eq!(
        manager.0.store.task(task.id).await.unwrap().state,
        TaskState::Failed
    );
}

#[tokio::test]
async fn cancel_observed_before_settlement_overrides_normal_exit() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    let prompt = "cancel after normal exit";
    let (gate, arrived, release) = execution_gate(prompt);
    manager.0.execution_gates.lock().await.settlement = Some(gate);
    let task = manager.start(fixture.request(prompt)).await.unwrap();
    execution_arrival(arrived, &task.id).await;
    assert_eq!(
        manager.cancel(&task.id, None).await.unwrap().state,
        TaskState::Cancelling
    );
    release.send(true).unwrap();
    let finished = manager.wait(&task.id, 5, None).await.unwrap();
    assert_eq!(finished.state, TaskState::Cancelled);
    assert_eq!(finished.exit_code, Some(0));
    assert_eq!(finished.output, "fixture answer");
    assert!(finished.error.is_none());
    assert!(finished.failure.is_none());
}

#[tokio::test]
async fn cancel_and_output_failure_preserve_current_precedence() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    fixture.before_output("printf '\\377\\n'\nexit 0");
    for cancel in [false, true] {
        let prompt = format!("invalid output with cancellation {cancel}");
        let (gate, arrived, release) = execution_gate(&prompt);
        manager.0.execution_gates.lock().await.settlement = Some(gate);
        let task = manager.start(fixture.request(&prompt)).await.unwrap();
        execution_arrival(arrived, &task.id).await;
        if cancel {
            assert_eq!(
                manager.cancel(&task.id, None).await.unwrap().state,
                TaskState::Cancelling
            );
        }
        release.send(true).unwrap();
        let finished = manager.wait(&task.id, 5, None).await.unwrap();
        if cancel {
            assert_eq!(finished.state, TaskState::Cancelled);
            assert!(finished.error.is_none());
            assert!(finished.failure.is_none());
        } else {
            assert_eq!(finished.state, TaskState::Failed);
            assert!(
                finished
                    .error
                    .unwrap()
                    .contains("stdout contains invalid UTF-8")
            );
            assert_eq!(
                finished.failure.unwrap().category,
                TaskFailureCategory::Protocol
            );
        }
    }
}

#[tokio::test]
async fn approval_expiry_wins_over_a_ready_decision() {
    use serde_json::json;
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    let mut settings = manager.settings().await.unwrap();
    let config = settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Codex)
        .unwrap();
    config.interactive_approval = true;
    config.permission = PermissionMode::AllowEdits;
    manager.save_settings(settings).await.unwrap();
    let cwd = &manager.0.data_dir;
    let thread = json!({"id":2,"result":{
        "thread":{"id":"native-session"},"approvalPolicy":"untrusted","approvalsReviewer":"user",
        "cwd":cwd,"sandbox":{"type":"workspaceWrite","networkAccess":false,"writableRoots":[]}
    }});
    let approval = json!({"id":0,"method":"item/commandExecution/requestApproval","params":{
        "threadId":"native-session","turnId":"turn","kind":"command","environmentId":"local","cwd":cwd,
        "itemId":"item","command":"fixture command","availableDecisions":["accept","cancel"]
    }});
    fixture.before_output(&format!(
        "IFS= read -r frame\nprintf '%s\\n' '{{\"id\":1,\"result\":{{}}}}'\n\
         IFS= read -r frame\nIFS= read -r frame\nprintf '%s\\n' '{thread}'\n\
         IFS= read -r frame\nprintf '%s\\n' '{{\"id\":3,\"result\":{{\"turn\":{{\"id\":\"turn\"}}}}}}' '{approval}'\n\
         while IFS= read -r frame; do\n case \"$frame\" in *'\"id\":0'*) printf '%s\\n' decided > decision-sent ;; esac\ndone\nexit 0"
    ));
    let prompt = "approval expiration";
    let (gate, arrived, release) = execution_gate(prompt);
    manager.0.execution_gates.lock().await.approval = Some(gate);
    let task = manager.start(fixture.request(prompt)).await.unwrap();
    execution_arrival(arrived, &task.id).await;
    let waiting = manager.task(&task.id).await.unwrap();
    assert_eq!(waiting.state, TaskState::WaitingInput);
    let request_id = waiting.pending_approval().unwrap().request_id.clone();
    let decision = manager.answer_approval(
        &task.id,
        ApprovalResponse {
            request_id,
            decision: ApprovalDecision::ApproveOnce,
        },
    );
    tokio::pin!(decision);
    assert!(futures_util::poll!(&mut decision).is_pending());
    let (decisions_at_expiry, observed) = oneshot::channel();
    assert!(
        release
            .send(super::execution::ApprovalExpiry {
                deadline: Instant::now() - Duration::from_secs(1),
                decisions_at_expiry,
            })
            .is_ok()
    );
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), observed)
            .await
            .unwrap()
            .unwrap(),
        1
    );
    assert_eq!(decision.await.unwrap_err().code, "approval_closed");
    fixture.wait_until_idle().await;
    let finished = manager.wait(&task.id, 5, None).await.unwrap();
    assert_eq!(finished.state, TaskState::Failed);
    assert_eq!(finished.error.as_deref(), Some("Approval timed out"));
    assert!(finished.approvals[0].decision.is_none());
    assert!(!cwd.join("decision-sent").exists());
}

#[tokio::test]
async fn post_spawn_protocol_error_preserves_cancellation_rules() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    let mut settings = manager.settings().await.unwrap();
    settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Codex)
        .unwrap()
        .interactive_approval = true;
    manager.save_settings(settings).await.unwrap();
    fixture.before_output("IFS= read -r frame\nprintf '%s\\n' '{\"id\":99,\"result\":{}}'\nexit 0");
    for cancel in [false, true] {
        let prompt = format!("bad handshake with cancellation {cancel}");
        let (gate, arrived, release) = execution_gate(&prompt);
        manager.0.execution_gates.lock().await.settlement = Some(gate);
        let task = manager.start(fixture.request(&prompt)).await.unwrap();
        execution_arrival(arrived, &task.id).await;
        assert_eq!(
            manager.task(&task.id).await.unwrap().state,
            TaskState::Running
        );
        if cancel {
            assert_eq!(
                manager.cancel(&task.id, None).await.unwrap().state,
                TaskState::Cancelling
            );
        }
        release.send(true).unwrap();
        let finished = manager.wait(&task.id, 5, None).await.unwrap();
        assert!(finished.provider_session_id.is_none());
        if cancel {
            assert_eq!(finished.state, TaskState::Cancelled);
            assert!(finished.error.is_none());
        } else {
            assert_eq!(finished.state, TaskState::Failed);
            assert_eq!(finished.error.as_deref(), Some("Unexpected Codex response"));
        }
    }
}

#[tokio::test]
async fn answer_storage_failure_keeps_the_current_error_path() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    let prompt = "answer file already exists";
    let (gate, arrived, release) = execution_gate(prompt);
    manager.0.execution_gates.lock().await.settlement = Some(gate);
    let task = manager.start(fixture.request(prompt)).await.unwrap();
    execution_arrival(arrived, &task.id).await;
    let path = manager
        .0
        .data_dir
        .join("logs")
        .join(format!("{}.output.txt", task.id));
    fs::write(&path, "existing file").unwrap();
    release.send(true).unwrap();
    let finished = manager.wait(&task.id, 5, None).await.unwrap();
    assert_eq!(finished.state, TaskState::Failed);
    assert_eq!(
        finished.error.as_deref(),
        Some("Service operation failed. Check the application log")
    );
    assert_eq!(finished.failure.unwrap().source, TaskFailureSource::Service);
    assert_eq!(finished.output, "fixture answer");
    assert!(finished.output_total_bytes.is_none());
    assert_eq!(fs::read_to_string(path).unwrap(), "existing file");
    fixture.wait_until_idle().await;
    assert!(process_rows(&fixture).is_empty());
}

#[tokio::test]
async fn cleanup_failure_preserves_the_original_failure_detail() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    fixture.before_output("printf '%s\\n' '{\"type\":\"turn.failed\",\"error\":{\"message\":\"original provider failure\"}}'\nexit 7");
    let prompt = "provider and cleanup failures";
    let (gate, arrived, release) = execution_gate(prompt);
    manager.0.execution_gates.lock().await.settlement = Some(gate);
    let task = manager.start(fixture.request(prompt)).await.unwrap();
    execution_arrival(arrived, &task.id).await;
    release.send(false).unwrap();
    let finished = manager.wait(&task.id, 5, None).await.unwrap();
    assert_eq!(finished.state, TaskState::Failed);
    assert_eq!(finished.exit_code, Some(7));
    let error = finished.error.unwrap();
    assert!(error.starts_with("original provider failure"), "{error}");
    assert!(error.contains("fixture cleanup unconfirmed"), "{error}");
    assert_eq!(
        finished.failure.unwrap().message,
        "original provider failure"
    );
}

#[tokio::test]
async fn inactivity_settings_and_task_overrides_validate_bounds_and_order() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    let mut settings = manager.settings().await.unwrap();
    for (warning, timeout) in [
        (Some(0), None),
        (None, Some(0)),
        (Some(86_401), None),
        (None, Some(86_401)),
        (Some(5), Some(5)),
        (Some(10), Some(5)),
    ] {
        settings.task_inactivity_warning_secs = warning;
        settings.task_inactivity_timeout_secs = timeout;
        assert_eq!(
            manager
                .save_settings(settings.clone())
                .await
                .unwrap_err()
                .code,
            "invalid_settings"
        );
    }
    for (warning, timeout) in [
        (Some(1), Some(86_400)),
        (Some(86_400), None),
        (None, Some(1)),
        (None, None),
    ] {
        settings.task_inactivity_warning_secs = warning;
        settings.task_inactivity_timeout_secs = timeout;
        settings = manager.save_settings(settings).await.unwrap();
        let saved = manager.settings().await.unwrap();
        assert_eq!(saved.task_inactivity_warning_secs, warning);
        assert_eq!(saved.task_inactivity_timeout_secs, timeout);
    }
    let mut request = fixture.request("check bounds");
    for timeout in [0, 86_401] {
        request.timeout_secs = Some(timeout);
        assert_eq!(
            manager.start(request.clone()).await.unwrap_err().code,
            "invalid_request"
        );
    }
    request.timeout_secs = Some(86_400);
    let task = manager.start(request).await.unwrap();
    assert_eq!(
        manager.wait(&task.id, 5, None).await.unwrap().state,
        TaskState::Succeeded
    );
    fixture.wait_until_idle().await;
}

#[tokio::test]
async fn task_wait_caps_single_waits_at_fifty_seconds() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    fixture.before_output(&fixture.gate("wait-ready", "release-wait"));
    let mut request = fixture.request("stay active while testing wait deadlines");
    request.timeout_secs = Some(180);
    let task = manager.start(request).await.unwrap();
    fixture.wait_for("wait-ready").await;

    tokio::time::pause();
    for (requested, expected) in [(3, 3), (50, 50), (120, 50)] {
        let wait = manager.wait(&task.id, requested, None);
        tokio::pin!(wait);
        assert!(futures_util::poll!(&mut wait).is_pending());
        tokio::time::advance(Duration::from_secs(expected - 1)).await;
        assert!(futures_util::poll!(&mut wait).is_pending());
        tokio::time::advance(Duration::from_secs(1)).await;
        let state = tokio::time::timeout(Duration::from_millis(10), wait)
            .await
            .unwrap()
            .unwrap()
            .state;
        assert_eq!(state, TaskState::Running);
    }
    tokio::time::resume();

    fs::write(fixture.directory.path().join("release-wait"), "").unwrap();
    assert_eq!(
        manager.wait(&task.id, 5, None).await.unwrap().state,
        TaskState::Succeeded
    );
}

#[tokio::test]
async fn inactivity_warns_once_per_silence_and_allows_completion_without_timeout() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    let mut settings = manager.settings().await.unwrap();
    settings.task_inactivity_warning_secs = Some(1);
    settings.task_inactivity_timeout_secs = None;
    manager.save_settings(settings).await.unwrap();
    fixture.before_output(&format!(
        "{}echo progress >&2\n{}echo output\n{}",
        fixture.gate("first", "resume-first"),
        fixture.gate("second", "resume-second"),
        fixture.gate("third", "finish"),
    ));
    let mut updates = manager.subscribe();
    let mut request = fixture.request("pause between outputs");
    request.timeout_secs = None;
    let task = manager.start(request).await.unwrap();
    for (index, release) in ["resume-first", "resume-second", "finish"]
        .iter()
        .enumerate()
    {
        let event = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let event = updates.recv().await.unwrap();
                if event.notice.is_some() {
                    break event;
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(event.task_id, task.id);
        assert_eq!(event.session_id, task.session_id);
        assert_eq!(event.state, TaskState::Running);
        assert_eq!(event.sequence, None);
        assert!(matches!(
            event.notice,
            Some(TaskStreamNotice::Inactivity {
                cli_id: CliId::Codex,
                inactive_secs: 1,
            })
        ));
        let current = manager.task(&task.id).await.unwrap();
        assert_eq!(current.events.len(), index);
        assert_eq!(current.last_activity_at.is_none(), index == 0);
        if index == 0 {
            assert!(
                tokio::time::timeout(Duration::from_millis(1200), updates.recv())
                    .await
                    .is_err()
            );
        }
        fs::write(fixture.directory.path().join(release), "").unwrap();
    }
    let finished = manager.wait(&task.id, 5, None).await.unwrap();
    assert_eq!(finished.state, TaskState::Succeeded);
    assert_eq!(finished.output, "fixture answer");
    fixture.wait_until_idle().await;
    let log = fs::read_to_string(fixture.directory.path().join("pivor.log")).unwrap();
    assert_eq!(
        log.lines()
            .filter(|line| line.contains("WARN") && line.contains("inactive_secs=1"))
            .count(),
        3
    );
}

#[tokio::test]
async fn inactivity_timeout_allows_a_final_save_and_still_reports_timeout() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    let mut settings = manager.settings().await.unwrap();
    settings.task_inactivity_warning_secs = Some(1);
    settings.task_inactivity_timeout_secs = Some(2);
    manager.save_settings(settings).await.unwrap();
    fixture.before_output(
        "trap 'sleep 0.1; echo saved > session; exit 0' TERM\nwhile :; do sleep 0.1; done",
    );
    let mut request = fixture.request("save session on TERM");
    request.timeout_secs = None;
    let mut updates = manager.subscribe();
    let task = manager.start(request).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while updates.recv().await.unwrap().notice.is_none() {}
    })
    .await
    .unwrap();
    assert_eq!(
        manager.task(&task.id).await.unwrap().state,
        TaskState::Running
    );
    assert!(!fixture.directory.path().join("session").exists());
    let result = manager.wait(&task.id, 7, None).await.unwrap();
    assert_eq!(result.state, TaskState::Failed, "{result:?}");
    assert_eq!(result.error.as_deref(), Some("Task timed out"));
    assert_eq!(
        result.failure.unwrap().category,
        TaskFailureCategory::Timeout
    );
    assert_eq!(
        fs::read_to_string(fixture.directory.path().join("session")).unwrap(),
        "saved\n"
    );
    fixture.wait_until_idle().await;
}

#[tokio::test]
async fn inactivity_override_skips_conflicting_warning_and_kills_unresponsive_group() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    let mut settings = manager.settings().await.unwrap();
    settings.task_inactivity_warning_secs = Some(1);
    settings.task_inactivity_timeout_secs = None;
    manager.save_settings(settings).await.unwrap();
    fixture
        .before_output("trap '' TERM\nwhile :; do printf . >> heartbeat; sleep 0.05; done &\nwait");
    let mut updates = manager.subscribe();
    let mut request = fixture.request("ignore TERM");
    request.timeout_secs = Some(1);
    let started = Instant::now();
    let task = manager.start(request).await.unwrap();
    let result = manager.wait(&task.id, 8, None).await.unwrap();
    assert_eq!(result.error.as_deref(), Some("Task timed out"));
    assert!(started.elapsed() >= Duration::from_secs(4));
    while let Ok(event) = updates.try_recv() {
        assert!(event.notice.is_none());
    }
    let heartbeat = fixture.directory.path().join("heartbeat");
    let bytes = fs::metadata(&heartbeat).unwrap().len();
    assert!(bytes > 0);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(fs::metadata(heartbeat).unwrap().len(), bytes);
    fixture.wait_until_idle().await;
}

#[tokio::test]
async fn stdout_and_stderr_activity_allow_tasks_to_outlive_the_idle_timeout() {
    let fixture = Fixture::new().await;
    let path = fixture.directory.path().join("fixture-cli");
    let original = fs::read_to_string(&path).unwrap();
    fs::write(
        path,
        original.replacen(
            "printf '%s\\n' ran >> executions",
            "for argument in \"$@\"; do stream=\"$argument\"; done\nfor index in 1 2 3 4 5 6 7 8; do sleep 0.25; printf '%s\\n' \"activity $index\" >&\"$stream\"; done\nprintf '%s\\n' ran >> executions",
            1,
        ),
    )
    .unwrap();
    let mut request = fixture.request("1");
    request.timeout_secs = Some(1);
    let started_at = tokio::time::Instant::now();
    let task = fixture.manager.start(request).await.unwrap();
    let first = fixture.manager.wait(&task.id, 5, None).await.unwrap();
    assert_eq!(first.state, TaskState::Succeeded, "{first:?}");
    assert!(started_at.elapsed() >= Duration::from_millis(1500));
    assert_eq!(first.output, "fixture answer");
    assert_eq!(
        first
            .events
            .iter()
            .filter(|event| event.text.starts_with("activity "))
            .count(),
        8
    );
    fixture.wait_until_idle().await;
    let started_at = tokio::time::Instant::now();
    let task = fixture
        .manager
        .resume(
            serde_json::from_value(serde_json::json!({
                "task_id": first.id, "prompt": "2", "timeout_secs": 1
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    let second = fixture.manager.wait(&task.id, 5, None).await.unwrap();
    assert_eq!(second.state, TaskState::Succeeded, "{second:?}");
    assert!(started_at.elapsed() >= Duration::from_millis(1500));
    assert_eq!(second.output, "fixture answer");
    assert_eq!(second.provider_session_id, first.provider_session_id);
    assert_eq!(
        second
            .events
            .iter()
            .filter(|event| event.kind == "stderr" && event.text.starts_with("activity "))
            .count(),
        8
    );
    fixture.wait_until_idle().await;
}

#[tokio::test]
async fn idle_timeout_fails_the_task_and_cleans_its_process_tree() {
    let fixture = Fixture::new().await;
    let path = fixture.directory.path().join("fixture-cli");
    let original = fs::read_to_string(&path).unwrap();
    let setup = original
        .split_once("printf '%s\\n' ran >> executions")
        .unwrap()
        .0;
    fs::write(
        path,
        format!("{setup}while :; do printf '.' >> descendant.alive; sleep 0.03; done &\nwhile :; do sleep 1; done\n"),
    )
    .unwrap();
    let mut request = fixture.request("silent process tree");
    request.timeout_secs = Some(1);
    let task = fixture.manager.start(request).await.unwrap();
    let result = fixture.manager.wait(&task.id, 5, None).await.unwrap();
    assert_eq!(result.state, TaskState::Failed, "{result:?}");
    assert_eq!(result.error.as_deref(), Some("Task timed out"));
    let heartbeat = fixture.directory.path().join("descendant.alive");
    let length = fs::metadata(&heartbeat).unwrap().len();
    assert!(length > 0);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(fs::metadata(heartbeat).unwrap().len(), length);
    fixture.wait_until_idle().await;
    let marker = crate::ipc::ipc_dir(fixture.directory.path()).join(format!("{}.done", task.id));
    let payload: serde_json::Value = serde_json::from_slice(&fs::read(marker).unwrap()).unwrap();
    assert_eq!(payload["state"], "failed");
    assert_eq!(payload["error"], "Task timed out");
}

#[tokio::test]
async fn closed_output_pipes_still_wait_for_exit_or_idle_timeout() {
    for (delay, expected) in [("0.2", TaskState::Succeeded), ("2", TaskState::Failed)] {
        let fixture = Fixture::new().await;
        let path = fixture.directory.path().join("fixture-cli");
        let original = fs::read_to_string(&path).unwrap();
        fs::write(path, format!("{original}\nexec 1>&- 2>&-\nsleep {delay}\n")).unwrap();
        let mut request = fixture.request("close pipes before exit");
        request.timeout_secs = Some(1);
        let task = fixture.manager.start(request).await.unwrap();
        let result = fixture.manager.wait(&task.id, 5, None).await.unwrap();
        assert_eq!(result.state, expected, "{result:?}");
        assert_eq!(result.output, "fixture answer");
        assert_eq!(
            result.error.as_deref(),
            (expected == TaskState::Failed).then_some("Task timed out")
        );
        fixture.wait_until_idle().await;
    }
}

#[tokio::test]
async fn exited_process_drains_buffered_output_and_cleans_inherited_pipes() {
    let fixture = Fixture::new().await;
    let path = fixture.directory.path().join("fixture-cli");
    let original = fs::read_to_string(&path).unwrap();
    let (setup, completion) = original
        .split_once("printf '%s\\n' ran >> executions")
        .unwrap();
    fs::write(
        path,
        format!("{setup}sleep 30 &\nfor index in 1 2 3 4 5 6 7 8 9 10; do printf '%s\\n' buffered; done\nprintf '%s\\n' ran >> executions{completion}"),
    )
    .unwrap();
    let mut request = fixture.request("exit before pipe EOF");
    request.timeout_secs = Some(1);
    let task = fixture.manager.start(request).await.unwrap();
    let result = fixture.manager.wait(&task.id, 5, None).await.unwrap();
    assert_eq!(result.state, TaskState::Succeeded, "{result:?}");
    assert_eq!(result.output, "fixture answer");
    assert_eq!(
        result
            .events
            .iter()
            .filter(|event| event.text == "buffered")
            .count(),
        10
    );
    fixture.wait_until_idle().await;
}

#[tokio::test]
async fn an_unavailable_marker_directory_still_allows_task_wait() {
    let fixture = Fixture::new().await;
    let dir = crate::ipc::ipc_dir(fixture.directory.path());
    assert!(crate::ipc::prepare_task(fixture.directory.path(), "fixture").is_some());
    fs::remove_dir(&dir).unwrap();
    fs::write(&dir, "blocked").unwrap();
    let manager = &fixture.manager;
    let task = manager
        .start(fixture.request("wait through the service"))
        .await
        .unwrap();
    assert!(task.wait_command.is_none());
    assert_eq!(
        manager.wait(&task.id, 5, None).await.unwrap().state,
        TaskState::Succeeded
    );
    fixture.wait_until_idle().await;
    fs::remove_file(dir).unwrap();
}

#[tokio::test]
async fn cancelled_running_and_queued_tasks_publish_completion_markers() {
    let fixture = Fixture::new().await;
    fs::write(
        fixture.directory.path().join("fixture-cli"),
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n    printf '%s\\n' 'codex 1.0.0'\n    exit 0\nfi\nsleep 30\n",
    )
    .unwrap();
    let manager = &fixture.manager;
    let running = manager.start(fixture.request("running")).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while manager.task(&running.id).await.unwrap().state != TaskState::Running {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let queued = manager.start(fixture.request("queued")).await.unwrap();
    assert_eq!(queued.state, TaskState::Queued);
    for task in [&queued, &running] {
        manager.cancel(&task.id, None).await.unwrap();
        let cancelled = manager.wait(&task.id, 5, None).await.unwrap();
        assert_eq!(cancelled.state, TaskState::Cancelled);
        if task.id == queued.id {
            assert!(cancelled.started_at.is_none());
        }
        let output = tokio::time::timeout(
            Duration::from_secs(2),
            tokio::process::Command::new("sh")
                .args(["-c", task.wait_command.as_deref().unwrap()])
                .kill_on_drop(true)
                .output(),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        let payload: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(payload["id"], task.id);
        assert_eq!(payload["state"], "cancelled");
        let marker =
            crate::ipc::ipc_dir(fixture.directory.path()).join(format!("{}.done", task.id));
        assert_eq!(fs::read(marker).unwrap(), output.stdout);
    }
    fixture.wait_until_idle().await;
}

#[tokio::test]
async fn history_cleanup_removes_selected_and_old_orphan_markers_only() {
    let fixture = Fixture::new().await;
    let manager = &fixture.manager;
    let task = manager.start(fixture.request("old task")).await.unwrap();
    let mut task = manager.wait(&task.id, 5, None).await.unwrap();
    assert_eq!(task.state, TaskState::Succeeded);
    fixture.wait_until_idle().await;
    let data_dir = fixture.directory.path();
    let ipc_dir = crate::ipc::ipc_dir(data_dir);
    let directories = [&ipc_dir, &data_dir.join("ipc")];
    let selected_id = task.id.clone();
    let orphan_id = uuid::Uuid::new_v4();
    let recent_id = uuid::Uuid::new_v4();
    let old_time = "2025-01-01T00:00:00Z";
    let modified = chrono::DateTime::parse_from_rfc3339(old_time).unwrap();
    for dir in directories {
        fs::create_dir_all(dir).unwrap();
        let selected_marker = dir.join(format!("{selected_id}.done"));
        if dir != &ipc_dir {
            fs::copy(
                ipc_dir.join(format!("{selected_id}.done")),
                &selected_marker,
            )
            .unwrap();
        }
        assert!(selected_marker.is_file());
        let orphan_marker = dir.join(format!("{orphan_id}.done"));
        fs::write(&orphan_marker, "old orphan").unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&orphan_marker)
            .unwrap()
            .set_modified(modified.into())
            .unwrap();
        fs::write(dir.join(format!("{recent_id}.done")), "recent orphan").unwrap();
        fs::write(dir.join("unrelated.done"), "unrelated").unwrap();
    }
    task.finished_at = Some(old_time.into());
    manager.0.store.save_task(task).await.unwrap();
    let retained = manager.start(fixture.request("recent task")).await.unwrap();
    assert_eq!(
        manager.wait(&retained.id, 5, None).await.unwrap().state,
        TaskState::Succeeded
    );
    fixture.wait_until_idle().await;
    fs::copy(
        ipc_dir.join(format!("{}.done", retained.id)),
        directories[1].join(format!("{}.done", retained.id)),
    )
    .unwrap();

    let result = manager
        .cleanup_history(CleanupHistoryRequest {
            before: "2025-01-02T00:00:00Z".into(),
        })
        .await
        .unwrap();
    assert_eq!(result.removed_tasks, 1);
    for dir in directories {
        assert!(!dir.join(format!("{selected_id}.done")).exists());
        assert!(!dir.join(format!("{orphan_id}.done")).exists());
        assert!(dir.join(format!("{recent_id}.done")).is_file());
        assert!(dir.join("unrelated.done").is_file());
        assert!(dir.join(format!("{}.done", retained.id)).is_file());
    }
}

#[tokio::test]
async fn history_cleanup_checks_legacy_markers_when_the_current_directory_is_unavailable() {
    for blocked in [false, true] {
        let fixture = Fixture::new().await;
        let data_dir = fixture.directory.path();
        let current = crate::ipc::ipc_dir(data_dir);
        if blocked {
            assert!(crate::ipc::prepare_task(data_dir, "fixture").is_some());
            fs::remove_dir(&current).unwrap();
            fs::write(&current, "blocked").unwrap();
        }
        let legacy = data_dir.join("ipc");
        fs::create_dir(&legacy).unwrap();
        let marker = legacy.join(format!("{}.done", uuid::Uuid::new_v4()));
        fs::write(&marker, "old orphan").unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&marker)
            .unwrap()
            .set_modified(
                chrono::DateTime::parse_from_rfc3339("2025-01-01T00:00:00Z")
                    .unwrap()
                    .into(),
            )
            .unwrap();
        fixture
            .manager
            .cleanup_history(CleanupHistoryRequest {
                before: "2025-01-02T00:00:00Z".into(),
            })
            .await
            .unwrap();
        assert!(!marker.exists());
    }
}
