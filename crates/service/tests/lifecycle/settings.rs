use super::*;

#[tokio::test]
async fn stale_settings_save_preserves_newer_workspace_restrictions() {
    let harness = Harness::new().await;
    let other_client = connect(&harness.dir.path().join("data")).await;
    let mut settings = harness.client.settings().await.unwrap();
    settings.restrict_workspaces = false;
    let mut current = harness.client.save_settings(&settings).await.unwrap();
    let mut stale = other_client.settings().await.unwrap();

    current.restrict_workspaces = true;
    let current = harness.client.save_settings(&current).await.unwrap();
    stale.max_concurrent_tasks = 2;
    assert_eq!(
        other_client.save_settings(&stale).await.unwrap_err().code,
        "settings_changed"
    );

    let mut latest = other_client.settings().await.unwrap();
    assert_eq!(latest.revision, current.revision);
    assert_eq!(latest.max_concurrent_tasks, current.max_concurrent_tasks);
    assert!(latest.restrict_workspaces);
    latest.max_concurrent_tasks = 2;
    let saved = other_client.save_settings(&latest).await.unwrap();
    assert_eq!(saved.revision, latest.revision + 1);
    assert_eq!(saved.max_concurrent_tasks, 2);
    assert!(saved.restrict_workspaces);
    harness.close().await;
}

#[tokio::test]
async fn authentication_workspace_and_disabled_agent_are_enforced() {
    let harness = Harness::new().await;
    let discovery: Discovery = serde_json::from_slice(
        &std::fs::read(harness.dir.path().join("data/runtime.json")).unwrap(),
    )
    .unwrap();
    let http = reqwest::Client::new();
    assert_ne!(discovery.mcp_token, discovery.token);
    assert!(!discovery.mcp_token.is_empty());
    for (path, token) in [
        ("/mcp", &discovery.token),
        ("/api/v1/tasks/example/approval", &discovery.mcp_token),
        ("/api/v1/service/stop", &discovery.mcp_token),
    ] {
        assert_eq!(
            http.post(format!("{}{path}", discovery.endpoint))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
    }
    assert_eq!(
        http.post(format!("{}/api/v1/shutdown", discovery.endpoint))
            .bearer_auth(&discovery.token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        http.get(format!("{}/api/v1/health", discovery.endpoint))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        http.get(format!("{}/api/v1/health", discovery.endpoint))
            .bearer_auth(&discovery.token)
            .header("Origin", "https://example.com")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let sibling = harness.dir.path().join("workspace-other");
    std::fs::create_dir(&sibling).unwrap();
    let mut request = harness.request("ready");
    request.cwd = sibling.to_string_lossy().into_owned();
    assert_eq!(
        harness.client.start(&request).await.unwrap_err().code,
        "workspace_denied"
    );
    let child = harness.workspace.join("nested");
    std::fs::create_dir(&child).unwrap();
    request.cwd = child.to_string_lossy().into_owned();
    let task = harness.client.start(&request).await.unwrap();
    assert_eq!(harness.finished(&task.id).await.state, TaskState::Succeeded);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&sibling, harness.workspace.join("escape")).unwrap();
        request.cwd = harness
            .workspace
            .join("escape")
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            harness.client.start(&request).await.unwrap_err().code,
            "workspace_denied"
        );
    }
    let mut settings = harness.client.settings().await.unwrap();
    settings.agents[0].enabled = false;
    harness.client.save_settings(&settings).await.unwrap();
    assert_eq!(
        harness
            .client
            .start(&harness.request("ready"))
            .await
            .unwrap_err()
            .code,
        "agent_unavailable"
    );
    harness.close().await;
}

#[tokio::test]
async fn optional_workspace_restriction_controls_start_and_resume_without_losing_paths() {
    let harness = Harness::new().await;
    let mut settings = harness.client.settings().await.unwrap();
    settings.restrict_workspaces = Settings::default().restrict_workspaces;
    assert!(!settings.restrict_workspaces);
    settings.workspaces.clear();
    settings = harness.client.save_settings(&settings).await.unwrap();
    let task = harness
        .client
        .start(&harness.request("remember:workspace context"))
        .await
        .unwrap();
    let original = harness.finished(&task.id).await;
    assert_eq!(original.state, TaskState::Succeeded);
    let canonical = std::fs::canonicalize(&harness.workspace).unwrap();
    assert_eq!(original.cwd, canonical.to_string_lossy());
    let mut request = harness.request("ready");
    for invalid in [
        "relative".into(),
        harness.dir.path().join("missing"),
        harness.workspace.join("fixture-args.json"),
    ] {
        request.cwd = invalid.to_string_lossy().into_owned();
        assert_eq!(
            harness.client.start(&request).await.unwrap_err().code,
            "invalid_workspace"
        );
    }
    settings.restrict_workspaces = true;
    settings = harness.client.save_settings(&settings).await.unwrap();
    assert_eq!(
        harness
            .client
            .start(&harness.request("ready"))
            .await
            .unwrap_err()
            .code,
        "workspace_denied"
    );
    let continuation = harness.continuation(&original.id, "recall");
    assert_eq!(
        harness.client.resume(&continuation).await.unwrap_err().code,
        "workspace_denied"
    );
    settings.workspaces = vec![
        harness
            .dir
            .path()
            .join("missing")
            .to_string_lossy()
            .into_owned(),
    ];
    assert_eq!(
        harness
            .client
            .save_settings(&settings)
            .await
            .unwrap_err()
            .code,
        "invalid_workspace"
    );
    settings.restrict_workspaces = false;
    let saved = harness.client.save_settings(&settings).await.unwrap();
    assert_eq!(saved.workspaces, settings.workspaces);
    let resumed = harness.client.resume(&continuation).await.unwrap();
    let result = harness.finished(&resumed.id).await;
    assert_eq!(result.state, TaskState::Succeeded);
    assert_eq!(result.output, "workspace context");
    assert_eq!(result.cwd, original.cwd);
    assert_eq!(result.session_id, original.session_id);
    assert_eq!(result.provider_session_id, original.provider_session_id);
    assert_eq!(result.parent_task_id, Some(original.id));
    harness.close().await;
}

#[tokio::test]
async fn missing_codex_writable_roots_do_not_prevent_disabling_write_access() {
    let harness = Harness::new().await;
    let mut settings = harness.client.settings().await.unwrap();
    let cache = harness.dir.path().join("cache");
    std::fs::create_dir(&cache).unwrap();
    settings.agents[0].permission = PermissionMode::AllowEdits;
    settings.agents[0].codex_sandbox.writable_roots = vec![cache.to_str().unwrap().into()];
    let mut saved = harness.client.save_settings(&settings).await.unwrap();
    std::fs::remove_dir(cache).unwrap();

    settings = saved.clone();
    settings.agents[0].permission = PermissionMode::ReadOnly;
    settings.max_concurrent_tasks = 1;
    let read_only = harness.client.save_settings(&settings).await.unwrap();
    assert_eq!(read_only.agents[0].permission, PermissionMode::ReadOnly);
    assert_eq!(read_only.max_concurrent_tasks, 1);
    assert_eq!(
        read_only.agents[0].codex_sandbox,
        saved.agents[0].codex_sandbox
    );

    settings = read_only.clone();
    settings.agents[0].enabled = false;
    let disabled = harness.client.save_settings(&settings).await.unwrap();
    assert!(!disabled.agents[0].enabled);
    assert_eq!(
        disabled.agents[0].codex_sandbox,
        saved.agents[0].codex_sandbox
    );

    saved.revision = disabled.revision;
    assert_eq!(
        harness.client.save_settings(&saved).await.unwrap_err().code,
        "invalid_settings"
    );
    harness.close().await;
}

#[tokio::test]
async fn codex_sandbox_settings_are_validated_persisted_and_applied_to_new_and_resumed_tasks() {
    let harness = Harness::new().await;
    let mut settings = harness.client.settings().await.unwrap();
    let cache = harness.dir.path().join("cache with spaces");
    std::fs::create_dir(&cache).unwrap();
    let canonical_cache = std::fs::canonicalize(&cache)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    settings.agents[0].permission = PermissionMode::AllowEdits;
    settings.agents[0].codex_sandbox = CodexSandboxConfig {
        network_access: true,
        writable_roots: vec![
            format!(" {} ", cache.display()),
            cache.to_string_lossy().into_owned(),
        ],
    };
    let mut saved = harness.client.save_settings(&settings).await.unwrap();
    assert!(saved.agents[0].codex_sandbox.network_access);
    assert_eq!(
        saved.agents[0].codex_sandbox.writable_roots.as_slice(),
        std::slice::from_ref(&canonical_cache)
    );
    assert_eq!(
        harness.client.settings().await.unwrap().agents[0].codex_sandbox,
        saved.agents[0].codex_sandbox
    );
    for root in [
        "relative".to_owned(),
        cache.join("missing").to_string_lossy().into_owned(),
        cache.join("file").to_string_lossy().into_owned(),
    ] {
        std::fs::write(cache.join("file"), b"fixture").unwrap();
        let mut invalid = saved.clone();
        invalid.agents[0].codex_sandbox.writable_roots = vec![root];
        assert_eq!(
            harness
                .client
                .save_settings(&invalid)
                .await
                .unwrap_err()
                .code,
            "invalid_settings"
        );
    }
    let mut invalid = saved.clone();
    invalid.agents[1].codex_sandbox.network_access = true;
    assert_eq!(
        harness
            .client
            .save_settings(&invalid)
            .await
            .unwrap_err()
            .code,
        "unsupported_permission"
    );
    let first = harness
        .client
        .start(&harness.request("remember:sandbox"))
        .await
        .unwrap();
    assert_eq!(
        harness.finished(&first.id).await.state,
        TaskState::Succeeded
    );
    let roots = format!(
        "sandbox_workspace_write.writable_roots={}",
        serde_json::to_string(&[canonical_cache]).unwrap()
    );
    let read_arguments = || -> Vec<String> {
        serde_json::from_slice(&std::fs::read(harness.workspace.join("fixture-args.json")).unwrap())
            .unwrap()
    };
    for argument in [
        "sandbox_workspace_write.network_access=true",
        roots.as_str(),
    ] {
        assert!(read_arguments().iter().any(|value| value == argument));
    }
    let second = harness
        .client
        .resume(&harness.continuation(&first.id, "recall"))
        .await
        .unwrap();
    let second = harness.finished(&second.id).await;
    assert_eq!(second.output, "sandbox");
    let context = second.permission_context.as_ref().unwrap();
    assert_eq!(context.settings_revision, saved.revision);
    assert_eq!(context.source, PermissionSource::Settings);
    assert_eq!(context.requested, None);
    assert_eq!(context.native_mode.as_deref(), Some("workspace-write"));
    assert_eq!(
        context.codex_sandbox,
        Some(CodexSandboxSummary {
            network_access: true,
            writable_root_count: 1
        })
    );
    assert!(
        read_arguments()
            .iter()
            .any(|value| value == "sandbox_workspace_write.network_access=true")
    );
    assert!(read_arguments().iter().any(|value| value == &roots));
    let mut request = harness.request("read-only");
    request.permission = Some(PermissionMode::ReadOnly);
    let task = harness.client.start(&request).await.unwrap();
    assert_eq!(harness.finished(&task.id).await.state, TaskState::Succeeded);
    let args = read_arguments();
    let context = task.permission_context.as_ref().unwrap();
    assert_eq!(context.native_mode.as_deref(), Some("read-only"));
    assert_eq!(context.configured, PermissionMode::AllowEdits);
    assert_eq!(context.requested, Some(PermissionMode::ReadOnly));
    assert_eq!(context.source, PermissionSource::Request);
    assert_eq!(
        context.codex_sandbox,
        Some(CodexSandboxSummary {
            network_access: false,
            writable_root_count: 0
        })
    );
    assert!(args.windows(2).any(|pair| pair == ["-s", "read-only"]));
    assert!(
        args.iter()
            .any(|value| value == "sandbox_workspace_write.network_access=false")
    );
    assert!(
        args.iter()
            .any(|value| value == "sandbox_workspace_write.writable_roots=[]")
    );
    let mut limited = saved.clone();
    limited.max_concurrent_tasks = 1;
    limited = harness.client.save_settings(&limited).await.unwrap();
    let blocker = harness
        .client
        .start(&harness.request("sleep"))
        .await
        .unwrap();
    let queued = harness
        .client
        .start(&harness.request("remember:frozen-sandbox"))
        .await
        .unwrap();
    assert_eq!(queued.state, TaskState::Queued);
    limited.agents[0].codex_sandbox = CodexSandboxConfig::default();
    assert_eq!(
        queued
            .permission_context
            .as_ref()
            .unwrap()
            .settings_revision,
        limited.revision
    );
    limited = harness.client.save_settings(&limited).await.unwrap();
    harness.client.cancel(&blocker.id).await.unwrap();
    harness.finished(&blocker.id).await;
    assert_eq!(
        harness.finished(&queued.id).await.state,
        TaskState::Succeeded
    );
    assert_eq!(
        harness
            .client
            .task(&queued.id)
            .await
            .unwrap()
            .permission_context,
        queued.permission_context
    );
    assert!(
        read_arguments()
            .iter()
            .any(|value| value == "sandbox_workspace_write.network_access=true")
    );
    assert!(read_arguments().iter().any(|value| value == &roots));
    let resumed = harness
        .client
        .resume(&harness.continuation(&queued.id, "recall"))
        .await
        .unwrap();
    assert_eq!(harness.finished(&resumed.id).await.output, "frozen-sandbox");
    assert!(
        read_arguments()
            .iter()
            .any(|value| value == "sandbox_workspace_write.network_access=false")
    );
    assert!(
        read_arguments()
            .iter()
            .any(|value| value == "sandbox_workspace_write.writable_roots=[]")
    );
    saved.revision = limited.revision;
    harness.client.save_settings(&saved).await.unwrap();
    harness.client.shutdown().await.unwrap();
    harness.server.await.unwrap().unwrap();
    let data = harness.dir.path().join("data");
    let server = tokio::spawn(pivor_service::serve(data.clone()));
    let client = connect(&data).await;
    assert_eq!(
        client.settings().await.unwrap().agents[0].codex_sandbox,
        saved.agents[0].codex_sandbox
    );
    let harness = Harness {
        client,
        server,
        ..harness
    };
    harness.close().await;
}

#[tokio::test]
async fn single_task_permission_allows_downgrade_and_rejects_escalation() {
    let harness = Harness::new().await;
    let mut settings = harness.client.settings().await.unwrap();
    settings.agents[0].permission = PermissionMode::ReadOnly;
    settings = harness.client.save_settings(&settings).await.unwrap();

    let mut escalated = harness.request("hello");
    escalated.permission = Some(PermissionMode::AllowEdits);
    let error = harness.client.start(&escalated).await.unwrap_err();
    assert_eq!(error.code, "permission_escalation_denied");

    settings.agents[0].permission = PermissionMode::AllowEdits;
    settings.max_concurrent_tasks = 2;
    harness.client.save_settings(&settings).await.unwrap();

    let mut first = harness.request("sleep");
    first.permission = Some(PermissionMode::ReadOnly);
    let mut second = harness.request("sleep");
    second.permission = Some(PermissionMode::ReadOnly);
    let first = harness.client.start(&first).await.unwrap();
    let second = harness.client.start(&second).await.unwrap();
    wait_until_running(&harness.client, &first.id).await;
    wait_until_running(&harness.client, &second.id).await;
    harness.client.cancel(&first.id).await.unwrap();
    harness.client.cancel(&second.id).await.unwrap();
    harness.finished(&first.id).await;
    harness.finished(&second.id).await;
    harness.close().await;
}
