use super::*;
use pivor_core::{CliId, McpConnectionEvent, McpProtocolCheck, Settings, TaskState};

struct IpcDirectory(std::path::PathBuf);

impl Drop for IpcDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(serde::Deserialize)]
struct TaskStateCase {
    state: TaskState,
    active: bool,
    terminal: bool,
    recovered: TaskState,
    history_cleanup: bool,
    diagnostic: bool,
}

fn task_state_cases() -> Vec<TaskStateCase> {
    serde_json::from_str(include_str!("../../core/tests/fixtures/task-states.json")).unwrap()
}

#[tokio::test]
async fn task_state_contract_controls_recovery_and_history() {
    let directory = tempfile::tempdir().unwrap();
    let _ipc = IpcDirectory(crate::ipc::ipc_dir(directory.path()));
    let path = directory.path().join("pivor.sqlite3");
    let store = Store::open(&path).await.unwrap();
    let mut records = Vec::new();
    for case in task_state_cases() {
        let id = serde_json::to_value(case.state).unwrap();
        let id = id.as_str().unwrap();
        let mut task = session_task(id, id);
        task.state = case.state;
        task.updated_at = "2020-01-01T00:00:00.000Z".into();
        task.output = format!("{id} output");
        task.error = Some(format!("{id} detail"));
        store.insert(task.clone(), None, "{}".into()).await.unwrap();
        records.push((case, task));
    }
    let candidates = store
        .history_candidates("2021-01-01T00:00:00.000Z".into(), vec![])
        .await
        .unwrap();
    for (case, task) in &records {
        assert_eq!(
            candidates.task_ids.contains(&task.id),
            case.history_cleanup,
            "{}",
            task.id
        );
    }
    drop(store);

    let store = Store::open(&path).await.unwrap();
    crate::recovery::recover(&store, directory.path())
        .await
        .unwrap();
    for (case, task) in records {
        let recovered = store.task(task.id.clone()).await.unwrap();
        assert_eq!(recovered.state, case.recovered, "{}", task.id);
        if case.terminal {
            assert_eq!(
                serde_json::to_value(recovered).unwrap(),
                serde_json::to_value(task).unwrap()
            );
        }
    }
}

#[tokio::test]
async fn task_state_contract_controls_worktree_occupancy() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(&directory.path().join("pivor.sqlite3"))
        .await
        .unwrap();
    for case in task_state_cases() {
        let id = serde_json::to_value(case.state).unwrap();
        let id = id.as_str().unwrap();
        let session = id.replace('_', "-");
        let mut task = session_task(id, &session);
        task.state = case.state;
        store.insert(task, None, "{}".into()).await.unwrap();
        let (task, occupied) = store.session_worktree_task(session).await.unwrap();
        assert_eq!(task.id, id);
        assert_eq!(occupied, case.active, "{id}");
    }
}

#[tokio::test]
async fn diagnostics_selects_only_terminal_task_states() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(&directory.path().join("pivor.sqlite3"))
        .await
        .unwrap();
    let cases = task_state_cases();
    for (index, case) in cases.iter().filter(|case| !case.diagnostic).enumerate() {
        let id = format!("active-{index}");
        let mut task = session_task(&id, &id);
        task.state = case.state;
        task.updated_at = "2025-01-01T00:00:00.000Z".into();
        store.insert(task, None, "{}".into()).await.unwrap();
        assert!(
            store
                .mcp_diagnostics(CliId::Codex, None)
                .await
                .unwrap()
                .task
                .is_none()
        );
    }
    for (index, case) in cases.iter().filter(|case| case.diagnostic).enumerate() {
        let id = format!("terminal-{index}");
        let mut task = session_task(&id, &id);
        task.state = case.state;
        task.updated_at = format!("2020-01-0{}T00:00:00.000Z", index + 1);
        task.error = Some(format!("{id} detail"));
        store.insert(task.clone(), None, "{}".into()).await.unwrap();
        let evidence = store
            .mcp_diagnostics(CliId::Codex, None)
            .await
            .unwrap()
            .task
            .unwrap();
        assert_eq!(evidence.task_id, id);
        assert_eq!(evidence.state, case.state);
        assert_eq!(evidence.finished_at, task.updated_at);
        assert_eq!(evidence.error, task.error);
    }
}

#[tokio::test]
async fn legacy_task_defaults_survive_save_and_reopen() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("pivor.sqlite3");
    let store = Store::open(&path).await.unwrap();
    let legacy = include_str!("../../core/tests/fixtures/legacy-task.json");
    let request = r#"{ "cli_id": "codex", "prompt": "Continue the original work" }"#;
    store
        .insert(
            session_task("legacy-first", "legacy-session"),
            None,
            "{}".into(),
        )
        .await
        .unwrap();
    store.run(move |connection| {
        connection.execute(
            "INSERT INTO tasks(id,idempotency_key,request,data) VALUES('legacy-turn','legacy-key',?1,?2)",
            params![request, legacy],
        ).map_err(failure)?;
        Ok(())
    }).await.unwrap();
    let mut settings = store.settings().await.unwrap();
    let cli = settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Codex)
        .unwrap();
    cli.permission = pivor_core::PermissionMode::AllowEdits;
    store.save_settings(settings).await.unwrap();
    let task = store.task("legacy-turn".into()).await.unwrap();
    store.save_task(task).await.unwrap();
    drop(store);

    let store = Store::open(&path).await.unwrap();
    let task = store.task("legacy-turn".into()).await.unwrap();
    assert_eq!(task.kind, TaskKind::Standard);
    assert!(!task.interactive_approval);
    assert!(task.approvals.is_empty());
    assert!(task.permission.is_none());
    assert!(task.permission_context.is_none());
    assert!(task.validation.is_none());
    assert!(task.agent_id.is_none());
    assert!(task.agent_name.is_none());
    assert!(task.agent_fallback_reason.is_none());
    assert!(task.summary_origin.is_none());
    assert!(task.resolved_model.is_none());
    assert!(task.resolved_reasoning_effort.is_none());
    assert_eq!(
        task.provider_session_id.as_deref(),
        Some("legacy-native-session")
    );
    assert_eq!(task.output, "Original output ✓");
    assert_eq!(task.session_id, "legacy-session");
    assert_eq!(task.parent_task_id.as_deref(), Some("legacy-first"));
    let history = store
        .session(
            pivor_core::GetSessionRequest {
                session_id: task.session_id.clone(),
                limit: None,
                cursor: None,
            },
            TaskKind::Standard,
        )
        .await
        .unwrap();
    assert_eq!(history.session.latest_task_id, task.id);
    assert!(history.session.has_native_session);
    assert_eq!(
        history
            .tasks
            .iter()
            .map(|turn| turn.id.as_str())
            .collect::<Vec<_>>(),
        ["legacy-first", "legacy-turn"]
    );
    assert_eq!(
        store
            .latest_session_task(CliId::Codex, "legacy-native-session".into())
            .await
            .unwrap()
            .unwrap()
            .id,
        task.id
    );
    assert_eq!(
        store
            .idempotent_task(Some("legacy-key".into()), request.into())
            .await
            .unwrap()
            .unwrap()
            .id,
        task.id
    );
    store
        .run(move |connection| {
            let (original, key): (String, String) = connection
                .query_row(
                    "SELECT request,idempotency_key FROM tasks WHERE id='legacy-turn'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .map_err(failure)?;
            assert_eq!(original, request);
            assert_eq!(key, "legacy-key");
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn recovery_marks_only_unresolved_deepseek_approvals_as_stop_unconfirmed() {
    let directory = tempfile::tempdir().unwrap();
    let _ipc = IpcDirectory(crate::ipc::ipc_dir(directory.path()));
    let path = directory.path().join("pivor.sqlite3");
    let store = Store::open(&path).await.unwrap();
    for (id, completed) in [("unresolved", false), ("completed", true)] {
        let mut task = session_task(id, id);
        task.cli_id = CliId::Deepseek;
        task.state = TaskState::Running;
        task.interactive_approval = true;
        store.insert(task, None, "{}".into()).await.unwrap();
        store
            .set_deepseek_tool_pending(id.into(), true)
            .await
            .unwrap();
        if completed {
            store
                .set_deepseek_tool_pending(id.into(), false)
                .await
                .unwrap();
        }
    }
    drop(store);

    let store = Store::open(&path).await.unwrap();
    crate::recovery::recover(&store, directory.path())
        .await
        .unwrap();
    let protected = store.unconfirmed_deepseek_tasks().await.unwrap();
    assert_eq!(protected.len(), 1);
    assert_eq!(protected[0].id, "unresolved");
    let completed = store.task("completed".into()).await.unwrap();
    assert_eq!(completed.state, TaskState::Interrupted);
    assert!(crate::adapters::unconfirmed_task_execution(&completed).is_none());
}

#[tokio::test]
async fn mcp_evidence_survives_restart_and_is_scoped_to_client_and_command() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("evidence.sqlite3");
    let store = Store::open(&path).await.unwrap();
    let check = McpProtocolCheck {
        checked_at: crate::now(),
        passed: true,
        detail: "passed".into(),
    };
    store
        .save_mcp_evidence("protocol", Some(CliId::Codex), "current", &check)
        .await
        .unwrap();
    assert!(
        store
            .mcp_diagnostics(CliId::Codex, Some("current".into()))
            .await
            .unwrap()
            .protocol
            .is_none()
    );
    store
        .save_mcp_evidence(
            crate::diagnostics::PROTOCOL_EVIDENCE,
            Some(CliId::Codex),
            "current",
            &check,
        )
        .await
        .unwrap();
    crate::diagnostics::record_connection(
        &store,
        McpConnectionEvent {
            client_id: Some(CliId::Codex),
            client_name: "client".into(),
            client_version: "1".into(),
            transport: "stdio".into(),
            config_key: Some("current".into()),
        },
    )
    .await
    .unwrap();
    crate::diagnostics::record_connection(
        &store,
        McpConnectionEvent {
            client_id: None,
            client_name: "manual".into(),
            client_version: "1".into(),
            transport: "http".into(),
            config_key: None,
        },
    )
    .await
    .unwrap();
    drop(store);
    let store = Store::open(&path).await.unwrap();
    let matching = store
        .mcp_diagnostics(CliId::Codex, Some("current".into()))
        .await
        .unwrap();
    assert!(matching.protocol.unwrap().passed);
    assert_eq!(matching.connection.unwrap().event.client_name, "client");
    assert_eq!(store.connection_history().await.unwrap().len(), 2);
    for (id, key) in [
        (CliId::Codex, Some("changed".into())),
        (CliId::Antigravity, Some("current".into())),
        (CliId::Codex, None),
    ] {
        let evidence = store.mcp_diagnostics(id, key).await.unwrap();
        assert!(evidence.protocol.is_none());
        assert!(evidence.connection.is_none());
    }
}

#[tokio::test]
async fn baseline_initializes_once_and_preserves_settings_and_tasks() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("baseline.sqlite3");
    let store = Store::open(&path).await.unwrap();
    let mut settings = Settings::default();
    settings.clis[0].executable = "/custom/codex".into();
    settings.workspaces = vec!["/custom/workspace".into()];
    let settings = store.save_settings(settings).await.unwrap();
    assert_eq!(settings.revision, 1);
    let task = session_task("first", "first");
    store
        .insert(task.clone(), Some("key".into()), "{}".into())
        .await
        .unwrap();
    let persisted = stored_settings(&path);
    drop(store);
    let store = Store::open(&path).await.unwrap();
    assert_eq!(stored_settings(&path), persisted);
    assert_eq!(
        serde_json::to_value(store.settings().await.unwrap()).unwrap(),
        serde_json::to_value(settings).unwrap()
    );
    assert_eq!(
        serde_json::to_value(store.task(task.id.clone()).await.unwrap()).unwrap(),
        serde_json::to_value(task).unwrap()
    );
    store
        .run(|connection| {
            assert_eq!(
                connection
                    .query_row("PRAGMA user_version", [], |row| row.get::<_, u32>(0))
                    .unwrap(),
                DATABASE_VERSION
            );
            assert_eq!(
                connection
                    .query_row("PRAGMA application_id", [], |row| row.get::<_, u32>(0))
                    .unwrap(),
                DATABASE_APPLICATION_ID
            );
            assert_eq!(
                connection
                    .query_row("PRAGMA foreign_keys", [], |row| row.get::<_, u32>(0))
                    .unwrap(),
                1
            );
            assert_eq!(
                connection
                    .query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))
                    .unwrap(),
                "wal"
            );
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn incompatible_databases_are_rejected_without_changing_schema_or_data() {
    for version in [0, 1, 2, 3, 4, 5, 6, 999] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("incompatible.sqlite3");
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch("CREATE TABLE existing(data TEXT); INSERT INTO existing VALUES('keep');")
            .unwrap();
        connection
            .pragma_update(None, "user_version", version)
            .unwrap();
        drop(connection);
        assert_eq!(
            Store::open(&path).await.err().unwrap().code,
            "unsupported_database_version"
        );
        let connection = Connection::open(&path).unwrap();
        assert_eq!(
            connection
                .query_row("SELECT data FROM existing", [], |row| row
                    .get::<_, String>(0))
                .unwrap(),
            "keep"
        );
        assert_eq!(
            connection
                .query_row("PRAGMA user_version", [], |row| row.get::<_, u32>(0))
                .unwrap(),
            version
        );
        assert_eq!(
            connection
                .query_row(
                    "SELECT count(*) FROM sqlite_schema WHERE type='table'",
                    [],
                    |row| row.get::<_, u32>(0)
                )
                .unwrap(),
            1
        );
        assert_eq!(
            connection
                .query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))
                .unwrap(),
            "delete"
        );
    }
    for version in [2, 999] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pivor.sqlite3");
        drop(Store::open(&path).await.unwrap());
        let connection = Connection::open(&path).unwrap();
        connection
            .pragma_update(None, "user_version", version)
            .unwrap();
        drop(connection);
        assert_eq!(
            Store::open(&path).await.err().unwrap().code,
            "unsupported_database_version"
        );
    }
}

#[test]
fn failed_baseline_creation_rolls_back_tables_and_version() {
    let mut connection = Connection::open_in_memory().unwrap();
    connection
        .execute_batch("PRAGMA max_page_count=2;")
        .unwrap();
    assert!(initialize(&mut connection).is_err());
    assert_eq!(
        connection
            .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row
                .get::<_, u32>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        connection
            .query_row("PRAGMA user_version", [], |row| row.get::<_, u32>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        connection
            .query_row("PRAGMA application_id", [], |row| row.get::<_, u32>(0))
            .unwrap(),
        0
    );
}

fn stored_settings(path: &Path) -> (String, u32) {
    Connection::open(path)
        .unwrap()
        .query_row(
            "SELECT data,schema_version FROM settings WHERE id=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

async fn seed_settings(path: &Path, version: u32, data: &serde_json::Value) {
    drop(Store::open(path).await.unwrap());
    Connection::open(path)
        .unwrap()
        .execute(
            "INSERT INTO settings(id,data,schema_version) VALUES(1,?1,?2)",
            params![data.to_string(), version],
        )
        .unwrap();
}

#[tokio::test]
async fn both_v1_cli_fields_migrate_once_on_open_without_changing_revision() {
    for field in ["agents", "clis"] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.sqlite3");
        let mut legacy = serde_json::json!({
            "revision": 37,
            "workspaces": ["/custom/workspace"],
            "notifications_enabled": true
        });
        let mut clis = Settings::default().clis;
        clis[0].executable = "/custom/codex".into();
        legacy[field] = serde_json::to_value(&clis).unwrap();
        seed_settings(&path, 1, &legacy).await;

        let store = Store::open(&path).await.unwrap();
        let persisted = stored_settings(&path);
        assert_eq!(persisted.1, 2);
        let mut expected = legacy;
        expected["clis"] = serde_json::to_value(clis).unwrap();
        expected["agents"] = serde_json::json!([]);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&persisted.0).unwrap(),
            expected
        );
        drop(store);

        let reopened = Store::open(&path).await.unwrap();
        assert_eq!(stored_settings(&path), persisted);
        let settings = reopened.settings().await.unwrap();
        assert_eq!(settings.revision, 37);
        assert!(settings.agents.is_empty());
        assert_eq!(settings.clis[0].executable, "/custom/codex");
        assert_eq!(reopened.save_settings(settings).await.unwrap().revision, 38);
    }
}

#[tokio::test]
async fn ambiguous_or_invalid_v1_settings_are_not_overwritten() {
    let clis = Settings::default().clis;
    for data in [
        serde_json::json!({"clis": [], "agents": clis, "workspaces": []}),
        serde_json::json!({"agents": [{"id": "agt_invalid"}], "workspaces": []}),
        serde_json::json!({"workspaces": []}),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.sqlite3");
        seed_settings(&path, 1, &data).await;
        assert_eq!(
            Store::open(&path).await.err().unwrap().code,
            "storage_error"
        );
        assert_eq!(stored_settings(&path), (data.to_string(), 1));
    }
}

#[tokio::test]
async fn v2_settings_load_without_repair_and_future_versions_are_preserved() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.sqlite3");
    let store = Store::open(&path).await.unwrap();
    let mut settings = Settings::default();
    settings.clis.pop();
    settings.agents.push(
        serde_json::from_value(serde_json::json!({
            "id": "agt_review", "name": "Review", "cli_id": "codex", "enabled": true
        }))
        .unwrap(),
    );
    store.save_settings(settings.clone()).await.unwrap();
    drop(store);
    let persisted = stored_settings(&path);
    assert_eq!(persisted.1, 2);
    let store = Store::open(&path).await.unwrap();
    let loaded = store.settings().await.unwrap();
    assert_eq!(loaded.clis.len(), settings.clis.len());
    assert_eq!(loaded.agents, settings.agents);
    assert_eq!(stored_settings(&path), persisted);
    drop(store);
    Connection::open(&path)
        .unwrap()
        .execute("UPDATE settings SET schema_version=3", [])
        .unwrap();
    let persisted = stored_settings(&path);
    assert_eq!(
        Store::open(&path).await.err().unwrap().code,
        "unsupported_settings_version"
    );
    assert_eq!(stored_settings(&path), persisted);
}

#[tokio::test]
async fn v2_settings_require_explicit_agents_without_read_time_conversion() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.sqlite3");
    let data = serde_json::json!({"clis": [], "workspaces": []});
    seed_settings(&path, 2, &data).await;
    let store = Store::open(&path).await.unwrap();
    assert_eq!(store.settings().await.unwrap_err().code, "storage_error");
    assert_eq!(stored_settings(&path), (data.to_string(), 2));
}

#[tokio::test]
async fn optional_workspace_settings_default_off_and_persist_when_enabled() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.sqlite3");
    let mut legacy = serde_json::to_value(Settings::default()).unwrap();
    for field in [
        "agents",
        "restrict_workspaces",
        "default_worktree",
        "revision",
    ] {
        legacy.as_object_mut().unwrap().remove(field);
    }
    legacy["workspaces"] = serde_json::json!(["/custom/workspace"]);
    seed_settings(&path, 1, &legacy).await;
    let store = Store::open(&path).await.unwrap();
    let mut settings = store.settings().await.unwrap();
    assert_eq!(settings.revision, 0);
    assert!(!settings.restrict_workspaces);
    assert!(!settings.default_worktree);
    assert_eq!(settings.workspaces, vec!["/custom/workspace"]);
    settings.restrict_workspaces = true;
    store.save_settings(settings).await.unwrap();
    drop(store);
    let store = Store::open(&path).await.unwrap();
    let settings = store.settings().await.unwrap();
    assert!(settings.restrict_workspaces);
    assert_eq!(settings.workspaces, vec!["/custom/workspace"]);
}

#[tokio::test]
async fn recovery_marks_old_pending_tasks_interrupted_without_replaying_history() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("tasks.sqlite3");
    let store = Store::open(&path).await.unwrap();
    let mut task = TaskRecord {
        kind: TaskKind::Standard,
        summary_origin: None,
        id: "unfinished".into(),
        session_id: "unfinished".into(),
        parent_task_id: None,
        handoff: None,
        permission: None,
        permission_context: None,
        interactive_approval: false,
        approvals: Vec::new(),
        execution_cwd: None,
        cli_id: CliId::Codex,
        agent_id: None,
        agent_name: None,
        agent_fallback_reason: None,
        caller: None,
        cwd: "/workspace".into(),
        worktree_path: None,
        worktree_branch: None,
        prompt: "test".into(),
        files: None,
        model: None,
        reasoning_effort: None,
        resolved_model: None,
        resolved_reasoning_effort: None,
        state: TaskState::Running,
        started_at: None,
        finished_at: None,
        last_activity_at: None,
        queue_position: None,
        queue_wait_reason: None,
        created_at: crate::now(),
        updated_at: crate::now(),
        provider_session_id: None,
        output: String::new(),
        output_offset: None,
        output_total_bytes: None,
        validation: None,
        output_next_offset: None,
        error: None,
        failure: None,
        exit_code: None,
        output_truncated: false,
        output_source_truncated: None,
        answer_span: None,
        output_storage_shortfall: None,
        events: vec![],
        dispatch_created: None,
        wait_command: None,
    };
    store.insert(task.clone(), None, "{}".into()).await.unwrap();
    let mut waiting = session_task("waiting", "waiting");
    waiting.interactive_approval = true;
    waiting.state = TaskState::WaitingInput;
    store.insert(waiting, None, "{}".into()).await.unwrap();
    for index in 0..101 {
        task.id = format!("done-{index}");
        task.session_id = task.id.clone();
        task.state = TaskState::Succeeded;
        store.insert(task.clone(), None, "{}".into()).await.unwrap();
    }
    drop(store);
    let store = Store::open(&path).await.unwrap();
    let _ipc = IpcDirectory(crate::ipc::ipc_dir(directory.path()));
    crate::recovery::recover(&store, directory.path())
        .await
        .unwrap();
    assert_eq!(
        store.task("waiting".into()).await.unwrap().state,
        TaskState::Interrupted
    );
    assert_eq!(
        store.task("unfinished".into()).await.unwrap().state,
        TaskState::Interrupted
    );
    assert_eq!(
        store.task("done-0".into()).await.unwrap().state,
        TaskState::Succeeded
    );
    assert_eq!(store.tasks(TaskKind::Standard).await.unwrap().len(), 100);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn recovery_terminates_recorded_orphan_process_and_clears_its_row() {
    use crate::process::ProcessIdentity;
    use std::os::unix::process::{CommandExt, ExitStatusExt};

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("tasks.sqlite3");
    let store = Store::open(&path).await.unwrap();
    let mut task = TaskRecord {
        kind: TaskKind::Standard,
        summary_origin: None,
        id: "orphan".into(),
        session_id: "orphan".into(),
        parent_task_id: None,
        handoff: None,
        permission: None,
        permission_context: None,
        interactive_approval: false,
        approvals: Vec::new(),
        execution_cwd: None,
        cli_id: CliId::Codex,
        agent_id: None,
        agent_name: None,
        agent_fallback_reason: None,
        caller: None,
        cwd: "/workspace".into(),
        worktree_path: None,
        worktree_branch: None,
        prompt: "test".into(),
        files: None,
        model: None,
        reasoning_effort: None,
        resolved_model: None,
        resolved_reasoning_effort: None,
        state: TaskState::Running,
        started_at: Some(crate::now()),
        finished_at: None,
        last_activity_at: None,
        queue_position: None,
        queue_wait_reason: None,
        created_at: crate::now(),
        updated_at: crate::now(),
        provider_session_id: None,
        output: String::new(),
        output_offset: None,
        output_total_bytes: None,
        validation: None,
        output_next_offset: None,
        error: None,
        failure: None,
        exit_code: None,
        output_truncated: false,
        output_source_truncated: None,
        answer_span: None,
        output_storage_shortfall: None,
        events: vec![],
        dispatch_created: None,
        wait_command: None,
    };
    store.insert(task.clone(), None, "{}".into()).await.unwrap();
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .unwrap();
    let pid = child.id();
    let identity = ProcessIdentity {
        pid,
        pgid: Some(pid as i32),
        started_at_us: crate::process::process_start_time(pid),
    };
    assert!(identity.started_at_us.is_some());
    store
        .save_task_process("orphan".into(), identity)
        .await
        .unwrap();
    task.id = "mismatch".into();
    task.session_id = "mismatch".into();
    store.insert(task, None, "{}".into()).await.unwrap();
    let mismatched_identity = ProcessIdentity {
        pid,
        pgid: Some(1),
        started_at_us: crate::process::process_start_time(pid),
    };
    store
        .save_task_process("mismatch".into(), mismatched_identity.clone())
        .await
        .unwrap();
    assert_eq!(
        store
            .save_task_process(
                "missing-task".into(),
                ProcessIdentity {
                    pid: std::process::id(),
                    pgid: None,
                    started_at_us: None,
                },
            )
            .await
            .unwrap_err()
            .code,
        "storage_error"
    );
    drop(store);
    let reaper = tokio::task::spawn_blocking(move || child.wait().unwrap());
    let store = Store::open(&path).await.unwrap();
    let _ipc = IpcDirectory(crate::ipc::ipc_dir(directory.path()));
    crate::recovery::recover(&store, directory.path())
        .await
        .unwrap();
    let recovered = store.task("orphan".into()).await.unwrap();
    assert_eq!(recovered.state, TaskState::Interrupted);
    let error = recovered.error.unwrap_or_default();
    assert!(error.contains("leftover process group was cleaned up"));
    let processes: std::collections::HashMap<_, _> =
        store.task_processes().await.unwrap().into_iter().collect();
    assert!(!processes.contains_key("orphan"));
    assert!(!processes.contains_key("missing-task"));
    let mismatched_task = store.task("mismatch".into()).await.unwrap();
    assert_eq!(mismatched_task.state, TaskState::Interrupted);
    assert!(
        mismatched_task
            .error
            .unwrap()
            .contains("leftover process identity changed")
    );
    drop(store);
    let store = Store::open(&path).await.unwrap();
    crate::recovery::recover(&store, directory.path())
        .await
        .unwrap();
    assert_eq!(
        store
            .task_processes()
            .await
            .unwrap()
            .into_iter()
            .find(|(task_id, _)| task_id == "mismatch"),
        Some(("mismatch".into(), mismatched_identity))
    );
    let status = reaper.await.unwrap();
    assert_eq!(status.signal(), Some(libc::SIGKILL));
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn recovery_cleans_lingering_process_for_terminal_task_without_rewriting_its_result() {
    use crate::process::ProcessIdentity;
    use std::os::unix::process::{CommandExt, ExitStatusExt};

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("tasks.sqlite3");
    let store = Store::open(&path).await.unwrap();
    let mut task = session_task("terminal", "terminal");
    task.finished_at = Some(task.updated_at.clone());
    store.insert(task.clone(), None, "{}".into()).await.unwrap();
    let mut child = std::process::Command::new("sleep")
        .arg("15")
        .process_group(0)
        .spawn()
        .unwrap();
    let pid = child.id();
    let started_at_us = crate::process::process_start_time(pid);
    assert!(started_at_us.is_some());
    store
        .save_task_process(
            task.id.clone(),
            ProcessIdentity {
                pid,
                pgid: Some(pid as i32),
                started_at_us,
            },
        )
        .await
        .unwrap();
    drop(store);
    let reaper = tokio::task::spawn_blocking(move || child.wait().unwrap());
    let store = Store::open(&path).await.unwrap();
    crate::recovery::recover(&store, directory.path())
        .await
        .unwrap();
    assert!(store.task_processes().await.unwrap().is_empty());
    let status = reaper.await.unwrap();
    assert_eq!(status.signal(), Some(libc::SIGKILL));
    assert_eq!(
        serde_json::to_value(store.task(task.id.clone()).await.unwrap()).unwrap(),
        serde_json::to_value(task).unwrap(),
    );
}

fn session_task(id: &str, session_id: &str) -> TaskRecord {
    TaskRecord {
        kind: TaskKind::Standard,
        summary_origin: None,
        id: id.into(),
        session_id: session_id.into(),
        parent_task_id: (id != session_id).then(|| session_id.into()),
        handoff: None,
        permission: None,
        permission_context: None,
        interactive_approval: false,
        approvals: Vec::new(),
        execution_cwd: None,
        cli_id: CliId::Codex,
        agent_id: None,
        agent_name: None,
        agent_fallback_reason: None,
        caller: None,
        cwd: "/workspace".into(),
        worktree_path: None,
        worktree_branch: None,
        prompt: "  Project review\n\tReview   API ".into(),
        files: None,
        model: None,
        reasoning_effort: None,
        resolved_model: None,
        resolved_reasoning_effort: None,
        state: TaskState::Succeeded,
        started_at: None,
        finished_at: None,
        last_activity_at: None,
        queue_position: None,
        queue_wait_reason: None,
        created_at: crate::now(),
        updated_at: crate::now(),
        provider_session_id: Some(format!("native-{session_id}")),
        output: "€✓".repeat(1000),
        output_offset: None,
        output_total_bytes: None,
        validation: None,
        output_next_offset: None,
        error: None,
        failure: None,
        exit_code: Some(0),
        output_truncated: false,
        output_source_truncated: None,
        answer_span: None,
        output_storage_shortfall: None,
        events: vec![],
        dispatch_created: None,
        wait_command: None,
    }
}

#[tokio::test]
async fn kind_filters_apply_before_limits_and_session_history_aggregation() {
    use pivor_core::{GetSessionRequest, ListSessionsRequest};

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(&directory.path().join("tasks.sqlite3"))
        .await
        .unwrap();
    let mut summary = session_task("internal-first", "mixed");
    summary.kind = TaskKind::ContextSummary;
    summary.prompt = "Internal summary prompt".into();
    store
        .insert(summary.clone(), None, "{}".into())
        .await
        .unwrap();

    for id in ["legacy", "latest-standard"] {
        store
            .insert(session_task(id, "mixed"), None, "{}".into())
            .await
            .unwrap();
    }
    store
        .run(|connection| {
            connection
                .execute(
                    "UPDATE tasks SET data = json_remove(data, '$.kind') WHERE id = 'legacy'",
                    [],
                )
                .map_err(failure)?;
            Ok(())
        })
        .await
        .unwrap();
    for index in 0..101 {
        summary.id = format!("internal-{index}");
        store
            .insert(summary.clone(), None, "{}".into())
            .await
            .unwrap();
    }

    assert_eq!(store.tasks(TaskKind::Standard).await.unwrap().len(), 2);
    assert_eq!(
        store.tasks(TaskKind::ContextSummary).await.unwrap().len(),
        100
    );
    let standard_activity = store.task_activity(TaskKind::Standard).await.unwrap();
    assert_eq!(standard_activity.len(), 2);
    assert!(
        standard_activity
            .iter()
            .all(|(_, item)| item.kind == TaskKind::Standard)
    );
    let summary_activity = store.task_activity(TaskKind::ContextSummary).await.unwrap();
    assert_eq!(summary_activity.len(), 100);
    assert!(
        summary_activity
            .iter()
            .all(|(_, item)| item.kind == TaskKind::ContextSummary)
    );
    let query = ListSessionsRequest {
        limit: Some(1),
        page: None,
        ..Default::default()
    };
    let standard = store
        .sessions(query.clone(), TaskKind::Standard)
        .await
        .unwrap();
    assert_eq!(standard.sessions[0].title, "Project review Review API");
    assert_eq!(standard.sessions[0].latest_task_id, "latest-standard");
    assert_eq!(standard.sessions[0].task_count, 2);
    assert_eq!(standard.total, Some(1));
    let summaries = store
        .sessions(query, TaskKind::ContextSummary)
        .await
        .unwrap();
    assert_eq!(summaries.sessions[0].title, "Internal summary prompt");
    assert_eq!(summaries.sessions[0].latest_task_id, summary.id);
    assert_eq!(summaries.sessions[0].task_count, 102);
    assert_eq!(summaries.total, Some(1));

    let query = GetSessionRequest {
        session_id: "mixed".into(),
        cursor: None,
        limit: Some(1),
    };
    let first = store
        .session(query.clone(), TaskKind::Standard)
        .await
        .unwrap();
    assert_eq!(first.tasks[0].id, "legacy");
    let summary_page = store
        .session(query.clone(), TaskKind::ContextSummary)
        .await
        .unwrap();
    assert_eq!(summary_page.tasks[0].id, "internal-first");
    assert_eq!(
        store
            .session(
                GetSessionRequest {
                    cursor: summary_page.next_cursor,
                    ..query.clone()
                },
                TaskKind::Standard
            )
            .await
            .unwrap_err()
            .code,
        "invalid_cursor"
    );
    let second = store
        .session(
            GetSessionRequest {
                cursor: first.next_cursor,
                ..query
            },
            TaskKind::Standard,
        )
        .await
        .unwrap();
    assert_eq!(second.tasks[0].id, "latest-standard");
    assert_eq!(second.next_cursor, None);
    let native = store
        .latest_session_task(CliId::Codex, "native-mixed".into())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(native.id, "latest-standard");
    let (latest, _) = store.latest_turn_for_task("legacy".into()).await.unwrap();
    assert_eq!(latest.id, native.id);
    assert!(
        store
            .latest_turn_for_task(summary.id.clone())
            .await
            .is_err()
    );

    let history = store
        .handoff_history("mixed".into(), native.id, 1, true, i64::MAX)
        .await
        .unwrap()
        .unwrap();
    let ids: Vec<_> = history.turns.iter().map(|turn| turn.id.as_str()).collect();
    assert_eq!(ids, ["latest-standard", "legacy"]);
    assert_eq!(history.omitted, 0);
    assert!(
        store
            .handoff_history("mixed".into(), summary.id.clone(), 1, true, i64::MAX)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        !store
            .handoff_turns_exist(&["legacy", &summary.id])
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn projected_task_activity_matches_full_task_summary() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(&directory.path().join("tasks.sqlite3"))
        .await
        .unwrap();
    let first = session_task("first", "first");
    let mut resumed = session_task("resumed", "first");
    resumed.agent_id = Some(pivor_core::AgentId("agt_review".into()));
    resumed.agent_name = Some("Review".into());
    resumed.caller = Some("claude".into());
    resumed.prompt = format!("先\0{}", "测试🌍".repeat(50));
    resumed.state = TaskState::Failed;
    resumed.failure = Some(crate::task_failure::from_message(
        "sensitive error detail",
        pivor_core::TaskFailureSource::Service,
        pivor_core::TaskFailureCategory::Timeout,
    ));
    for task in [&first, &resumed] {
        store.insert(task.clone(), None, "{}".into()).await.unwrap();
    }

    let activities = store.task_activity(TaskKind::Standard).await.unwrap();
    assert_eq!(activities.len(), 2);
    assert_eq!(
        activities[0].1.failure_category,
        Some(pivor_core::TaskFailureCategory::Timeout)
    );
    assert!(
        !serde_json::to_string(&activities)
            .unwrap()
            .contains("sensitive error detail")
    );
    for ((created_at, summary), task) in activities.into_iter().zip([&resumed, &first]) {
        assert_eq!(created_at, task.created_at);
        assert_eq!(
            serde_json::to_value(summary).unwrap(),
            serde_json::to_value(TaskActivitySummary::from(task)).unwrap(),
        );
    }
}

#[tokio::test]
async fn task_activity_only_flags_unconfirmed_stops() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(&directory.path().join("tasks.sqlite3"))
        .await
        .unwrap();
    let mut task = session_task("task", "task");
    task.cli_id = CliId::Hermes;
    task.state = TaskState::Interrupted;
    store.insert(task.clone(), None, "{}".into()).await.unwrap();
    assert!(
        !store.task_activity(TaskKind::Standard).await.unwrap()[0]
            .1
            .stop_unconfirmed
    );

    task.started_at = Some(crate::now());
    store.save_task(task.clone()).await.unwrap();
    assert!(
        store.task_activity(TaskKind::Standard).await.unwrap()[0]
            .1
            .stop_unconfirmed
    );

    task.cli_id = CliId::Codex;
    store.save_task(task.clone()).await.unwrap();
    assert!(
        !store.task_activity(TaskKind::Standard).await.unwrap()[0]
            .1
            .stop_unconfirmed
    );

    store
        .save_task_process(
            task.id.clone(),
            crate::process::ProcessIdentity {
                pid: std::process::id(),
                pgid: None,
                started_at_us: None,
            },
        )
        .await
        .unwrap();
    assert!(
        store.task_activity(TaskKind::Standard).await.unwrap()[0]
            .1
            .stop_unconfirmed
    );
    task.state = TaskState::Running;
    store.save_task(task.clone()).await.unwrap();
    assert!(
        !store.task_activity(TaskKind::Standard).await.unwrap()[0]
            .1
            .stop_unconfirmed
    );
    task.state = TaskState::Failed;
    store.save_task(task.clone()).await.unwrap();
    assert!(
        store.task_activity(TaskKind::Standard).await.unwrap()[0]
            .1
            .stop_unconfirmed
    );
    store.save_task_and_clear_process(task).await.unwrap();
    assert!(
        !store.task_activity(TaskKind::Standard).await.unwrap()[0]
            .1
            .stop_unconfirmed
    );
}

#[tokio::test]
async fn baseline_constraints_reject_invalid_records_and_native_session_queries_use_index() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(&directory.path().join("tasks.sqlite3"))
        .await
        .unwrap();
    store
        .insert(session_task("first", "session"), None, "{}".into())
        .await
        .unwrap();
    store
        .insert(session_task("second", "session"), None, "{}".into())
        .await
        .unwrap();
    assert_eq!(
        store
            .latest_session_task(CliId::Codex, "native-session".into())
            .await
            .unwrap()
            .unwrap()
            .id,
        "second"
    );
    store.run(|connection| {
        for (id, data) in [
            ("invalid", "not json"),
            ("mismatch", r#"{"id":"other","session_id":"session","cli_id":"codex","state":"queued"}"#),
            ("no-session", r#"{"id":"no-session","cli_id":"codex","state":"queued"}"#),
            ("no-cli", r#"{"id":"no-cli","session_id":"session","state":"queued"}"#),
            ("no-state", r#"{"id":"no-state","session_id":"session","cli_id":"codex"}"#),
        ] {
            assert!(connection.execute("INSERT INTO tasks(id,request,data) VALUES(?1,'{}',?2)", params![id, data]).is_err());
        }
        assert!(connection.execute(r#"INSERT INTO tasks(id,request,data) VALUES('bad-request','invalid','{"id":"bad-request","session_id":"session","cli_id":"codex","state":"queued"}')"#, []).is_err());
        let mut statement = connection.prepare("EXPLAIN QUERY PLAN SELECT data FROM tasks WHERE json_extract(data, '$.cli_id') = json_extract(?1, '$') AND json_extract(data, '$.provider_session_id') = ?2 ORDER BY rowid DESC LIMIT 1").unwrap();
        let plan = statement.query_map(params!["\"codex\"", "native-session"], |row| row.get::<_, String>(3)).unwrap().collect::<Result<Vec<_>, _>>().unwrap().join(" ");
        assert!(plan.contains("tasks_native_session"), "{plan}");
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
        Ok(())
    }).await.unwrap();
}

#[tokio::test]
async fn history_preserves_entire_session_until_process_cleanup_is_confirmed() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(&directory.path().join("tasks.sqlite3"))
        .await
        .unwrap();
    for id in ["first", "second"] {
        let mut task = session_task(id, "session");
        if id == "second" {
            task.state = TaskState::Running;
        }
        task.updated_at = "2020-01-01T00:00:00.000Z".into();
        store.insert(task, None, "{}".into()).await.unwrap();
    }
    let before = "2021-01-01T00:00:00.000Z";
    assert!(
        store
            .history_candidates(before.into(), vec![])
            .await
            .unwrap()
            .task_ids
            .is_empty()
    );
    store
        .save_task_process(
            "second".into(),
            crate::process::ProcessIdentity {
                pid: std::process::id(),
                pgid: None,
                started_at_us: None,
            },
        )
        .await
        .unwrap();
    let mut task = store.task("second".into()).await.unwrap();
    task.state = TaskState::Succeeded;
    store.save_task(task.clone()).await.unwrap();
    let (selected, _) = store.cleanup_history(before.into(), vec![]).await.unwrap();
    assert!(selected.task_ids.is_empty());
    store
        .run(|connection| {
            assert!(
                connection
                    .execute("DELETE FROM tasks WHERE id='second'", [])
                    .is_err()
            );
            Ok(())
        })
        .await
        .unwrap();
    store.save_task_and_clear_process(task).await.unwrap();
    let (selected, _) = store
        .cleanup_history("2021-01-01T00:00:00.000Z".into(), vec![])
        .await
        .unwrap();
    assert_eq!(selected.task_ids.len(), 2);
}

#[tokio::test]
async fn history_cleanup_keeps_complete_live_sessions_and_never_reuses_deleted_keys_or_cursors() {
    use pivor_core::ListSessionsRequest;

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(&directory.path().join("tasks.sqlite3"))
        .await
        .unwrap();
    let mut last_sequence = 0i64;
    for (id, session, state, date) in [
        (
            "old-first",
            "old",
            TaskState::Succeeded,
            "2020-01-01T00:00:00.000Z",
        ),
        (
            "old-second",
            "old",
            TaskState::Failed,
            "2020-01-02T00:00:00.000Z",
        ),
        (
            "live-first",
            "live",
            TaskState::Succeeded,
            "2020-01-01T00:00:00.000Z",
        ),
        (
            "live-second",
            "live",
            TaskState::WaitingInput,
            "2020-01-02T00:00:00.000Z",
        ),
        (
            "recent-first",
            "recent",
            TaskState::Succeeded,
            "2020-01-01T00:00:00.000Z",
        ),
        (
            "recent-second",
            "recent",
            TaskState::Succeeded,
            "2025-01-01T00:00:00.000Z",
        ),
        (
            "protected",
            "protected",
            TaskState::Succeeded,
            "2020-01-01T00:00:00.000Z",
        ),
        (
            "last-old",
            "last-old",
            TaskState::Succeeded,
            "2020-01-01T00:00:00.000Z",
        ),
    ] {
        let mut record = session_task(id, session);
        record.state = state;
        record.updated_at = date.into();
        store
            .insert(
                record,
                Some(id.into()),
                serde_json::json!({"id": id}).to_string(),
            )
            .await
            .unwrap();
        last_sequence += 1;
    }
    let (selected, compacted) = store
        .cleanup_history("2021-01-01T00:00:00.000Z".into(), vec!["protected".into()])
        .await
        .unwrap();
    assert_eq!(selected.task_ids.len(), 3);
    assert_eq!(selected.session_count, 2);
    assert!(compacted);
    assert_eq!(store.history_counts().await.unwrap(), (5, 3));
    for id in ["old-first", "old-second", "last-old"] {
        assert_eq!(
            store.task(id.into()).await.unwrap_err().code,
            "task_not_found"
        );
        assert_eq!(
            store
                .idempotent_task(Some(id.into()), id.into())
                .await
                .unwrap_err()
                .code,
            "task_history_removed"
        );
        assert_eq!(
            store
                .insert(
                    session_task("replacement", "replacement"),
                    Some(id.into()),
                    id.into()
                )
                .await
                .unwrap_err()
                .code,
            "task_history_removed"
        );
    }
    for id in [
        "live-first",
        "live-second",
        "recent-first",
        "recent-second",
        "protected",
    ] {
        store.task(id.into()).await.unwrap();
    }
    store
        .insert(session_task("new", "new"), None, "{}".into())
        .await
        .unwrap();
    let row: i64 = store
        .run(|connection| {
            connection
                .query_row("SELECT rowid FROM tasks WHERE id='new'", [], |row| {
                    row.get(0)
                })
                .map_err(failure)
        })
        .await
        .unwrap();
    assert!(row > last_sequence);
    let sessions = store
        .sessions(ListSessionsRequest::default(), TaskKind::Standard)
        .await
        .unwrap();
    assert_eq!(sessions.sessions[0].id, "new");
    let live = sessions
        .sessions
        .iter()
        .find(|session| session.id == "live")
        .unwrap();
    assert_eq!(live.latest_task_id, "live-second");
    assert_eq!(live.state, TaskState::WaitingInput);
    assert_eq!(
        sessions
            .sessions
            .iter()
            .find(|session| session.id == "recent")
            .unwrap()
            .latest_task_id,
        "recent-second"
    );
}

#[tokio::test]
async fn legacy_settings_use_default_scheduling_and_retention() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.sqlite3");
    let mut legacy = serde_json::to_value(Settings::default()).unwrap();
    for field in [
        "agents",
        "max_concurrent_tasks",
        "max_active_tasks",
        "allow_concurrent_directory_writes",
        "history_retention_days",
    ] {
        legacy.as_object_mut().unwrap().remove(field);
    }
    seed_settings(&path, 1, &legacy).await;
    let store = Store::open(&path).await.unwrap();
    let settings = store.settings().await.unwrap();
    assert_eq!(settings.max_concurrent_tasks, 4);
    assert_eq!(settings.max_active_tasks, 32);
    assert!(!settings.allow_concurrent_directory_writes);
    assert_eq!(settings.history_retention_days, None);
}

#[tokio::test]
async fn concurrent_directory_write_setting_survives_reopening_storage() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.sqlite3");
    let mut settings = Settings::default();
    assert!(!settings.allow_concurrent_directory_writes);

    for allowed in [true, false] {
        let store = Store::open(&path).await.unwrap();
        settings.allow_concurrent_directory_writes = allowed;
        settings = store.save_settings(settings).await.unwrap();
        drop(store);

        let reopened = Store::open(&path).await.unwrap();
        assert_eq!(
            reopened
                .settings()
                .await
                .unwrap()
                .allow_concurrent_directory_writes,
            allowed
        );
    }
}

#[tokio::test]
async fn session_directory_counts_filtered_sessions_and_supports_page_numbers() {
    use pivor_core::{AgentId, ListSessionsRequest};

    let directory = tempfile::tempdir().unwrap();
    let workspace = directory.path().join("other-workspace");
    std::fs::create_dir(&workspace).unwrap();
    let workspace = workspace
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let store = Store::open(&directory.path().join("tasks.sqlite3"))
        .await
        .unwrap();
    let agent = AgentId("agt_review".into());
    for id in ["a", "b", "c", "d", "e"] {
        let mut task = session_task(id, id);
        if id == "a" || id == "c" {
            task.cli_id = CliId::Zcode;
            task.agent_id = Some(agent.clone());
            task.cwd = workspace.clone();
            task.prompt = "Audit pagination".into();
        }
        store.insert(task, None, "{}".into()).await.unwrap();
    }
    store
        .insert(session_task("followup", "a"), None, "{}".into())
        .await
        .unwrap();
    let mut system = session_task("system", "system");
    system.kind = TaskKind::ContextSummary;
    store.insert(system, None, "{}".into()).await.unwrap();

    let request = ListSessionsRequest {
        limit: Some(2),
        page: Some(1),
        ..Default::default()
    };
    for (page, expected, has_next) in [
        (1, &["a", "e"][..], true),
        (2, &["d", "c"], true),
        (3, &["b"], false),
        (4, &[], false),
        (u32::MAX, &[], false),
    ] {
        let result = store
            .sessions(
                ListSessionsRequest {
                    page: Some(page),
                    ..request.clone()
                },
                TaskKind::Standard,
            )
            .await
            .unwrap();
        let ids: Vec<_> = result
            .sessions
            .iter()
            .map(|item| item.id.as_str())
            .collect();
        assert_eq!(ids, expected, "page {page}");
        assert_eq!(result.total, Some(5), "page {page}");
        assert_eq!(result.next_cursor.is_some(), has_next, "page {page}");
    }

    for (page, id, has_next) in [(1, "a", true), (2, "c", false)] {
        let filtered = store
            .sessions(
                ListSessionsRequest {
                    cli_id: Some(CliId::Zcode),
                    agent_id: Some(agent.clone()),
                    cwd: Some(workspace.clone()),
                    query: Some(" AUDIT ".into()),
                    limit: Some(1),
                    page: Some(page),
                    ..Default::default()
                },
                TaskKind::Standard,
            )
            .await
            .unwrap();
        assert_eq!(filtered.total, Some(2));
        assert_eq!(filtered.sessions.len(), 1);
        assert_eq!(filtered.sessions[0].id, id);
        assert_eq!(filtered.next_cursor.is_some(), has_next);
    }

    let summaries = store
        .sessions(request, TaskKind::ContextSummary)
        .await
        .unwrap();
    assert_eq!(summaries.total, Some(1));
    assert_eq!(summaries.sessions.len(), 1);
    assert_eq!(summaries.sessions[0].id, "system");
    assert!(summaries.next_cursor.is_none());
}

#[tokio::test]
async fn session_directory_rejects_zero_page_and_combined_pagination() {
    use pivor_core::ListSessionsRequest;

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(&directory.path().join("tasks.sqlite3"))
        .await
        .unwrap();
    for (page, cursor) in [(0, None), (1, Some("0:1".into()))] {
        let error = store
            .sessions(
                ListSessionsRequest {
                    page: Some(page),
                    cursor,
                    ..Default::default()
                },
                TaskKind::Standard,
            )
            .await
            .unwrap_err();
        assert_eq!(error.code, "invalid_request");
    }
}

#[tokio::test]
async fn session_directory_pages_all_history_and_keeps_snapshot_membership() {
    use pivor_core::{GetSessionRequest, ListSessionsRequest};

    let directory = tempfile::tempdir().unwrap();
    let workspace = directory.path().join("workspace with spaces");
    std::fs::create_dir(&workspace).unwrap();
    let workspace = workspace
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let store = Store::open(&directory.path().join("tasks.sqlite3"))
        .await
        .unwrap();
    for index in 0..105 {
        let id = format!("session-{index}");
        let mut task = session_task(&id, &id);
        if index == 0 {
            task.cli_id = CliId::Zcode;
            task.cwd = workspace.clone();
        }
        store.insert(task, None, "{}".into()).await.unwrap();
    }
    let first = store
        .sessions(
            ListSessionsRequest {
                limit: Some(50),
                page: None,
                ..Default::default()
            },
            TaskKind::Standard,
        )
        .await
        .unwrap();
    assert_eq!(first.sessions.len(), 50);
    assert_eq!(first.total, Some(105));
    assert_eq!(first.sessions[0].id, "session-104");
    assert_eq!(first.sessions[0].title, "Project review Review API");
    assert!(first.sessions[0].has_native_session);
    store
        .insert(
            session_task("new-session", "new-session"),
            None,
            "{}".into(),
        )
        .await
        .unwrap();
    let mut followup = session_task("followup", "session-0");
    followup.cli_id = CliId::Zcode;
    followup.cwd = workspace.clone();
    store.insert(followup, None, "{}".into()).await.unwrap();
    let second = store
        .sessions(
            ListSessionsRequest {
                limit: Some(50),
                cursor: first.next_cursor,
                page: None,
                ..Default::default()
            },
            TaskKind::Standard,
        )
        .await
        .unwrap();
    let third = store
        .sessions(
            ListSessionsRequest {
                limit: Some(50),
                cursor: second.next_cursor,
                page: None,
                ..Default::default()
            },
            TaskKind::Standard,
        )
        .await
        .unwrap();
    assert_eq!(second.sessions.len(), 50);
    assert_eq!(third.sessions.len(), 5);
    assert_eq!(second.total, Some(105));
    assert_eq!(third.total, Some(105));
    assert_eq!(third.sessions.last().unwrap().id, "session-0");
    assert!(third.next_cursor.is_none());
    let ids: std::collections::HashSet<_> = first
        .sessions
        .iter()
        .chain(&second.sessions)
        .chain(&third.sessions)
        .map(|session| &session.id)
        .collect();
    assert_eq!(ids.len(), 105);
    let latest = store
        .sessions(ListSessionsRequest::default(), TaskKind::Standard)
        .await
        .unwrap();
    assert_eq!(latest.total, Some(106));
    assert_eq!(latest.sessions[0].id, "session-0");
    assert_eq!(latest.sessions[0].latest_task_id, "followup");
    assert_eq!(latest.sessions[0].task_count, 2);
    let filtered = store
        .sessions(
            ListSessionsRequest {
                cwd: Some(workspace),
                cli_id: Some(CliId::Zcode),
                query: Some("REVIEW".into()),
                page: None,
                ..Default::default()
            },
            TaskKind::Standard,
        )
        .await
        .unwrap();
    assert_eq!(filtered.sessions.len(), 1);
    assert_eq!(filtered.total, Some(1));
    assert_eq!(filtered.sessions[0].id, "session-0");
    let detail = store
        .session(
            GetSessionRequest {
                session_id: "session-0".into(),
                cursor: None,
                limit: Some(1),
            },
            TaskKind::Standard,
        )
        .await
        .unwrap();
    assert_eq!(detail.session.latest_task_id, "followup");
    assert_eq!(detail.tasks[0].id, "session-0");
    assert!(detail.tasks[0].output_preview.chars().count() <= 256);
    assert!(detail.tasks[0].output_preview.ends_with('…'));
    let next = store
        .session(
            GetSessionRequest {
                session_id: "session-0".into(),
                cursor: detail.next_cursor,
                limit: Some(1),
            },
            TaskKind::Standard,
        )
        .await
        .unwrap();
    assert_eq!(next.tasks[0].id, "followup");
    assert!(next.next_cursor.is_none());
    assert_eq!(
        store
            .session(
                GetSessionRequest {
                    session_id: "session-1".into(),
                    cursor: Some("1".into()),
                    limit: None
                },
                TaskKind::Standard
            )
            .await
            .unwrap_err()
            .code,
        "invalid_cursor"
    );
}

#[tokio::test]
async fn session_rounds_preserve_identity_and_idempotent_requests_after_restart() {
    use pivor_core::{GetSessionRequest, ListSessionsRequest};

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("tasks.sqlite3");
    let store = Store::open(&path).await.unwrap();
    for (id, parent, cli) in [
        ("first", None, CliId::Codex),
        ("second", Some("first"), CliId::Codex),
        ("third", Some("second"), CliId::Codex),
        ("other", None, CliId::Zcode),
        ("orphan", Some("deleted"), CliId::Codex),
    ] {
        let session = if ["first", "second", "third"].contains(&id) {
            "first"
        } else {
            id
        };
        let mut task = session_task(id, session);
        task.cli_id = cli;
        task.parent_task_id = parent.map(str::to_owned);
        store
            .insert(task, Some(id.into()), "{}".into())
            .await
            .unwrap();
    }
    drop(store);
    let store = Store::open(&path).await.unwrap();
    for id in ["first", "second", "third"] {
        let task = store.task(id.into()).await.unwrap();
        assert_eq!(task.session_id, "first");
        assert_eq!(task.reasoning_effort, None);
        assert_eq!(task.model, None);
    }
    let sessions = store
        .sessions(ListSessionsRequest::default(), TaskKind::Standard)
        .await
        .unwrap();
    assert_eq!(sessions.sessions.len(), 3);
    let session = store
        .session(
            GetSessionRequest {
                session_id: "first".into(),
                cursor: None,
                limit: None,
            },
            TaskKind::Standard,
        )
        .await
        .unwrap();
    assert_eq!(session.session.latest_task_id, "third");
    assert_eq!(session.session.task_count, 3);
    assert_eq!(session.tasks.len(), 3);
    assert_eq!(
        store
            .idempotent_task(Some("second".into()), "{}".into())
            .await
            .unwrap()
            .unwrap()
            .id,
        "second"
    );
    drop(store);
    let store = Store::open(&path).await.unwrap();
    assert_eq!(
        store.task("third".into()).await.unwrap().session_id,
        "first"
    );
    assert_eq!(
        store
            .sessions(ListSessionsRequest::default(), TaskKind::Standard)
            .await
            .unwrap()
            .sessions
            .len(),
        3
    );
}
