use super::*;

pub(super) fn assert_deepseek_patch(
    workspace: &std::path::Path,
    provider: &str,
    model: &str,
    effort: Option<&str>,
) {
    let patch: Vec<Value> = serde_yaml_ng::from_slice(
        &std::fs::read(workspace.join("fixture-harness-runtime.yml")).unwrap(),
    )
    .unwrap();
    let entry = patch
        .iter()
        .find(|entry| entry["id"] == "agent-default-model")
        .unwrap();
    let config = &entry["config"];
    assert_eq!(config["provider"], provider);
    assert_eq!(config["model"], model);
    match effort {
        Some(effort) => assert_eq!(config["reasoningEffort"], effort),
        None => assert!(config.get("reasoningEffort").is_none(), "{config:?}"),
    }
    let arguments = fixture_arguments(workspace);
    let path = arguments
        .windows(2)
        .find(|pair| pair[0] == "--patch")
        .unwrap();
    assert!(!std::path::Path::new(&path[1]).exists());
}

#[cfg(unix)]
#[tokio::test]
async fn slow_version_finishes_in_the_background_and_is_shared_by_submissions() {
    use std::os::unix::fs::PermissionsExt;

    let harness = Harness::new().await;
    let launcher = harness.dir.path().join("slow-update-check");
    let fixture = env!("CARGO_BIN_EXE_pivor-test-agent").replace('\'', "'\\''");
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = --version ]; then printf x >> \"$0.count\"; printf 'codex 1.2.3\\n'; /bin/sleep 6; exit 0; fi\nexec '{fixture}' \"$@\"\n"
    );
    std::fs::write(&launcher, script).unwrap();
    std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut settings = harness.client.settings().await.unwrap();
    settings.clis[0].executable = launcher.to_string_lossy().into_owned();
    harness.client.save_settings(&settings).await.unwrap();
    for _ in 0..2 {
        let statuses = tokio::time::timeout(Duration::from_secs(3), harness.client.clis())
            .await
            .unwrap()
            .unwrap();
        assert!(statuses[0].startup_checking);
        assert!(!statuses[0].startup_verified);
        assert!(statuses[0].available);
        assert_eq!(statuses[0].startup_timeout_secs, None);
        assert_eq!(statuses[0].resolved_path.as_deref(), launcher.to_str());
        assert!(statuses[1].startup_verified);
    }
    let started = harness
        .client
        .start(&harness.request("ready"))
        .await
        .unwrap();
    let status = &harness.client.clis().await.unwrap()[0];
    assert!(status.startup_verified);
    assert!(!status.startup_checking);
    assert_eq!(status.startup_timeout_secs, None);
    assert_eq!(
        std::fs::read(launcher.with_extension("count")).unwrap(),
        b"x"
    );
    assert_eq!(
        harness.finished(&started.id).await.state,
        TaskState::Succeeded
    );
    harness.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn version_timeout_keeps_the_selected_launcher_available_for_tasks() {
    use std::os::unix::fs::PermissionsExt;

    let harness = Harness::new().await;
    let launcher = harness.dir.path().join("slow-version");
    let fixture = env!("CARGO_BIN_EXE_pivor-test-agent").replace('\'', "'\\''");
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = --version ]; then /bin/sleep 60; exit 0; fi\nexec '{fixture}' \"$@\"\n"
    );
    std::fs::write(&launcher, script).unwrap();
    std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut settings = harness.client.settings().await.unwrap();
    settings.clis[0].executable = launcher.to_string_lossy().into_owned();
    harness.client.save_settings(&settings).await.unwrap();
    let scan = harness
        .client
        .discover_executables(&DiscoverExecutablesRequest {
            cli_id: CliId::Codex,
            executable: settings.clis[0].executable.clone(),
            mode: ExecutableDiscoveryMode::Check,
        })
        .await
        .unwrap();
    assert_eq!(scan.resolved_path.as_deref(), launcher.to_str());
    let candidate = &scan.candidates[0];
    assert!(!candidate.startup_verified);
    assert_eq!(candidate.startup_timeout_secs, Some(30));
    assert_eq!(
        candidate.detail,
        "CLI version check timed out after 30 seconds"
    );
    assert!(candidate.version.is_none());
    let status = &harness.client.clis().await.unwrap()[0];
    assert!(status.available);
    assert!(!status.startup_verified);
    assert!(!status.startup_checking);
    assert_eq!(status.startup_timeout_secs, Some(30));
    assert_eq!(status.resolved_path.as_deref(), launcher.to_str());
    assert_eq!(status.detail, candidate.detail);
    let started = harness
        .client
        .start(&harness.request("ready"))
        .await
        .unwrap();
    let finished = harness.finished(&started.id).await;
    assert_eq!(finished.state, TaskState::Succeeded);
    harness.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn rejects_broken_launchers_before_queueing_and_explains_runtime_failures() {
    use std::os::unix::fs::PermissionsExt;

    let harness = Harness::new().await;
    let launcher = harness.dir.path().join("broken-codex");
    std::fs::write(
        &launcher,
        b"#!/bin/sh\nprintf 'Error: codex not found in PATH\\n' >&2\nexit 127\n",
    )
    .unwrap();
    std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut settings = harness.client.settings().await.unwrap();
    settings.clis[0].executable = launcher.to_string_lossy().into_owned();
    settings = harness.client.save_settings(&settings).await.unwrap();
    let statuses = harness.client.clis().await.unwrap();
    assert!(!statuses[0].available);
    assert!(!statuses[0].startup_verified);
    assert_eq!(statuses[0].startup_timeout_secs, None);
    assert_eq!(statuses[0].resolved_path.as_deref(), launcher.to_str());
    let error = harness
        .client
        .start(&harness.request("ready"))
        .await
        .unwrap_err();
    assert_eq!(error.code, "cli_startup_failed");
    assert!(error.message.contains("codex not found in PATH"));
    assert!(error.message.contains(launcher.to_str().unwrap()));
    assert!(harness.client.tasks().await.unwrap().is_empty());

    settings.clis[0].executable = env!("CARGO_BIN_EXE_pivor-test-agent").into();
    settings = harness.client.save_settings(&settings).await.unwrap();
    assert!(harness.client.clis().await.unwrap()[0].startup_verified);
    let started = harness
        .client
        .start(&harness.request("remember:startup-fixed"))
        .await
        .unwrap();
    let first = harness.finished(&started.id).await;
    assert_eq!(first.state, TaskState::Succeeded);
    let resumed = harness
        .client
        .resume(&harness.continuation(&first.id, "recall"))
        .await
        .unwrap();
    let second = harness.finished(&resumed.id).await;
    assert_eq!(second.state, TaskState::Succeeded);
    assert_eq!(second.provider_session_id, first.provider_session_id);
    assert_eq!(second.output, "startup-fixed");

    std::fs::write(&launcher, b"#!/bin/sh\nif [ \"$1\" = --version ]; then printf 'codex-cli 1.0.0\\n'; exit 0; fi\nprintf 'Error: runtime helper not found\\n' >&2\nexit 127\n").unwrap();
    settings.clis[0].executable = launcher.to_string_lossy().into_owned();
    harness.client.save_settings(&settings).await.unwrap();
    assert!(harness.client.clis().await.unwrap()[0].available);
    let started = harness
        .client
        .start(&harness.request("ready"))
        .await
        .unwrap();
    let failed = harness.finished(&started.id).await;
    assert_eq!(failed.exit_code, Some(127));
    assert_eq!(failed.state, TaskState::Failed);
    let error = failed.error.unwrap();
    assert!(error.contains("exit code 127"));
    assert!(error.contains("runtime helper not found"));
    assert!(error.contains(launcher.to_str().unwrap()));
    assert!(!error.contains("Some("));
    harness.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn queued_turns_keep_their_entry_and_switching_entries_preserves_native_sessions() {
    use std::os::unix::fs::PermissionsExt;

    let harness = Harness::new().await;
    let mut entries = Vec::new();
    for name in ["first", "second"] {
        let entry = harness
            .dir
            .path()
            .join(format!("{name} installation/codex"));
        std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
        let fixture = env!("CARGO_BIN_EXE_pivor-test-agent").replace('\'', "'\\''");
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" != --version ]; then printf '{name}\\n' >> used-entry.txt; printf '%s\\n' \"$PATH\" >> used-path.txt; fi\nexec '{fixture}' \"$@\"\n"
        );
        std::fs::write(&entry, script).unwrap();
        std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o755)).unwrap();
        entries.push(entry);
    }
    let mut settings = harness.client.settings().await.unwrap();
    settings.max_concurrent_tasks = 1;
    settings.clis[0].executable = entries[0].to_string_lossy().into_owned();
    settings = harness.client.save_settings(&settings).await.unwrap();
    let first = harness
        .client
        .start(&harness.request("remember:entry context"))
        .await
        .unwrap();
    let first = harness.finished(&first.id).await;
    assert_eq!(first.state, TaskState::Succeeded);
    let blocker = harness
        .client
        .start(&harness.request("sleep"))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !harness.workspace.join("used-entry.txt").exists()
            || std::fs::read_to_string(harness.workspace.join("used-entry.txt"))
                .unwrap()
                .lines()
                .count()
                < 2
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let queued = harness
        .client
        .resume(&harness.continuation(&first.id, "recall"))
        .await
        .unwrap();
    assert_eq!(queued.state, TaskState::Queued);
    settings.clis[0].executable = entries[1].to_string_lossy().into_owned();
    harness.client.save_settings(&settings).await.unwrap();
    let discovered = harness
        .client
        .discover_executables(&DiscoverExecutablesRequest {
            cli_id: CliId::Codex,
            executable: settings.clis[0].executable.clone(),
            mode: ExecutableDiscoveryMode::Full,
        })
        .await
        .unwrap();
    assert_eq!(discovered.resolved_path.as_deref(), entries[1].to_str());
    assert!(discovered.candidates[0].startup_verified);
    harness.client.cancel(&blocker.id).await.unwrap();
    let second = harness.finished(&queued.id).await;
    assert_eq!(second.state, TaskState::Succeeded);
    assert_eq!(second.output, "entry context");
    let third = harness
        .client
        .resume(&harness.continuation(&second.id, "recall"))
        .await
        .unwrap();
    let third = harness.finished(&third.id).await;
    assert_eq!(third.state, TaskState::Succeeded);
    assert_eq!(third.output, "entry context");
    assert_eq!(third.session_id, first.session_id);
    assert_eq!(third.provider_session_id, first.provider_session_id);
    assert_eq!(
        std::fs::read_to_string(harness.workspace.join("used-entry.txt")).unwrap(),
        "first\nfirst\nfirst\nsecond\n"
    );
    let environments = std::fs::read_to_string(harness.workspace.join("used-path.txt")).unwrap();
    let environments = environments.lines().collect::<Vec<_>>();
    assert_eq!(environments[0], environments[2]);
    std::fs::remove_file(&entries[1]).unwrap();
    let missing = harness
        .client
        .discover_executables(&DiscoverExecutablesRequest {
            cli_id: CliId::Codex,
            executable: settings.clis[0].executable.clone(),
            mode: ExecutableDiscoveryMode::Full,
        })
        .await
        .unwrap();
    assert!(missing.resolved_path.is_none());
    assert_eq!(
        harness
            .client
            .resume(&harness.continuation(&third.id, "recall"))
            .await
            .unwrap_err()
            .code,
        "cli_unavailable"
    );
    harness.close().await;
}

#[tokio::test]
async fn adapters_complete_with_native_flags() {
    let harness = Harness::new().await;
    for id in CliId::ALL {
        let mut request = harness.request("ready");
        request.cli_id = Some(id);
        let started = harness.client.start(&request).await.unwrap();
        assert_eq!(started.session_id, started.id);
        let result = harness.finished(&started.id).await;
        assert_eq!(result.state, TaskState::Succeeded, "{result:?}");
        assert_eq!(result.output, "fixture ready");
        assert_eq!(
            result.provider_session_id.as_deref(),
            Some(format!("fixture-session-{}", started.id).as_str())
        );
        let args: Vec<String> = serde_json::from_slice(
            &std::fs::read(harness.workspace.join("fixture-args.json")).unwrap(),
        )
        .unwrap();
        if id == CliId::Hermes {
            assert!(
                args.windows(2)
                    .any(|pair| pair == ["--format", "stream-json"])
            );
            assert!(
                args.windows(2)
                    .any(|pair| pair[0] == "--in" && pair[1] == result.cwd)
            );
            assert!(args.iter().any(|arg| arg == "--oneshot"));
            assert!(args.iter().any(|arg| arg == "--query=ready"));
            assert!(
                !args
                    .iter()
                    .any(|arg| arg == "--yolo" || arg == "--safe-mode")
            );
            continue;
        }
        assert!(args.iter().any(|arg| arg
            == if matches!(id, CliId::Codex | CliId::Deepseek) {
                "read-only"
            } else {
                "plan"
            }));
    }
    harness.close().await;
}

#[tokio::test]
async fn adapters_resume_the_exact_native_session_and_keep_history() {
    let harness = Harness::new().await;
    for cli_id in CliId::ALL {
        let mut request = harness.request("remember:original context");
        request.cli_id = Some(cli_id);
        let started = harness.client.start(&request).await.unwrap();
        let original = harness.finished(&started.id).await;
        let continued = harness
            .client
            .resume(&harness.continuation(&original.id, "recall"))
            .await
            .unwrap();
        assert_ne!(continued.id, original.id);
        assert_eq!(continued.session_id, original.session_id);
        assert_eq!(
            continued.parent_task_id.as_deref(),
            Some(original.id.as_str())
        );
        assert_eq!(continued.cwd, original.cwd);
        assert_eq!(continued.cli_id, original.cli_id);
        let result = harness.finished(&continued.id).await;
        assert_eq!(result.state, TaskState::Succeeded, "{result:?}");
        assert_eq!(result.output, "original context");
        assert_eq!(result.provider_session_id, original.provider_session_id);
        let args: Vec<String> = serde_json::from_slice(
            &std::fs::read(harness.workspace.join("fixture-args.json")).unwrap(),
        )
        .unwrap();
        let session = original.provider_session_id.unwrap();
        assert!(args.windows(2).any(|pair| pair[0]
            == if cli_id == CliId::Codex {
                "--"
            } else if cli_id == CliId::Antigravity {
                "--conversation"
            } else if cli_id == CliId::Deepseek {
                "--session-id"
            } else {
                "--resume"
            }
            && pair[1] == session));
        assert!(
            !args
                .iter()
                .any(|value| value == "--last" || value == "--continue")
        );
        let next = harness
            .client
            .resume(&harness.continuation(&result.id, "recall"))
            .await
            .unwrap();
        assert_eq!(harness.finished(&next.id).await.output, "original context");
    }
    harness.close().await;
}

#[tokio::test]
async fn deepseek_enforces_permissions_model_and_terminal_outcomes() {
    let harness = Harness::new().await;
    let mut settings = harness.client.settings().await.unwrap();
    let cli = settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Deepseek)
        .unwrap();
    cli.model = Some("unsupported-model".into());
    assert_eq!(
        harness
            .client
            .save_settings(&settings)
            .await
            .unwrap_err()
            .code,
        "invalid_request"
    );
    let cli = settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Deepseek)
        .unwrap();
    cli.model = None;
    cli.permission = PermissionMode::AllowEdits;
    harness.client.save_settings(&settings).await.unwrap();
    let mut request = harness.request("--permission-mode danger-full-access");
    request.cli_id = Some(CliId::Deepseek);
    let started = harness.client.start(&request).await.unwrap();
    assert_eq!(
        harness.finished(&started.id).await.state,
        TaskState::Succeeded
    );
    let args: Vec<String> = serde_json::from_slice(
        &std::fs::read(harness.workspace.join("fixture-args.json")).unwrap(),
    )
    .unwrap();
    assert!(
        args.windows(2)
            .any(|pair| pair == ["--permission-mode", "workspace-write"])
    );
    assert!(
        args.windows(2)
            .any(|pair| pair == ["--approval-policy", "never"])
    );
    assert_eq!(args[args.len() - 2], "--");
    assert_eq!(args.last(), Some(&request.prompt));
    for prompt in ["null-reason", "startup-error", "missing-end", "nonzero"] {
        request.prompt = prompt.into();
        let started = harness.client.start(&request).await.unwrap();
        let result = harness.finished(&started.id).await;
        assert_eq!(result.state, TaskState::Failed, "{result:?}");
        if prompt == "startup-error" {
            assert_eq!(result.error.as_deref(), Some("fixture startup failed"));
        }
    }
    harness.close().await;
}

#[tokio::test]
async fn deepseek_restores_native_auto_only_until_a_constrained_resume_succeeds() {
    let h = Harness::new().await;
    std::fs::write(h.workspace.join("fixture-harness-native-permissions"), b"").unwrap();
    let mut settings = h.client.settings().await.unwrap();
    let index = settings
        .clis
        .iter()
        .position(|cli| cli.id == CliId::Deepseek)
        .unwrap();
    let root = h.dir.path().join("extra with spaces");
    let root_text = root.to_string_lossy().into_owned();
    let cli = &mut settings.clis[index];
    cli.permission = PermissionMode::AllowEdits;
    cli.auto_review = true;
    cli.deepseek_sandbox.writable_roots = vec![root_text.clone()];
    let mut settings = h.client.save_settings(&settings).await.unwrap();
    assert_eq!(
        settings.clis[index].deepseek_sandbox.writable_roots,
        [root_text]
    );

    let mut request = h.request("auto with directory draft");
    request.cli_id = Some(CliId::Deepseek);
    let first = h.client.start(&request).await.unwrap();
    let first = h.finished(&first.id).await;
    assert_eq!(first.state, TaskState::Succeeded, "{first:?}");
    let check_turn = |turn: &TaskRecord, mode, auto, plugin, root: Option<&str>| {
        let context = turn.permission_context.as_ref().unwrap();
        assert_eq!(context.native_mode.as_deref(), Some(mode));
        assert_eq!(context.auto_review, auto);
        assert_eq!(
            context
                .deepseek_sandbox
                .as_ref()
                .unwrap()
                .writable_root_count,
            u32::from(root.is_some())
        );
        let args = fixture_arguments(&h.workspace);
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--permission-mode", mode])
        );
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--approval-policy", "never"])
        );
        assert_eq!(
            args.windows(2)
                .find(|pair| pair[0] == "--add-dir")
                .map(|pair| pair[1].as_str()),
            root
        );
        let patch: Vec<Value> = serde_yaml_ng::from_slice(
            &std::fs::read(h.workspace.join("fixture-harness-runtime.yml")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            patch
                .iter()
                .any(|entry| entry["insert"][0]["id"] == "auto-review"),
            plugin
        );
    };
    check_turn(&first, "auto", true, true, None);

    settings.clis[index].auto_review = false;
    assert_eq!(
        h.client.save_settings(&settings).await.unwrap_err().code,
        "invalid_settings"
    );
    std::fs::create_dir(&root).unwrap();
    let mut settings = h.client.save_settings(&settings).await.unwrap();
    let root = root.canonicalize().unwrap();
    assert_eq!(
        settings.clis[index].deepseek_sandbox.writable_roots,
        [root.to_str().unwrap()]
    );

    let failed = h
        .client
        .resume(&h.continuation(&first.id, "startup-error"))
        .await
        .unwrap();
    let failed = h.finished(&failed.id).await;
    assert_eq!(failed.state, TaskState::Failed);
    check_turn(&failed, "workspace-write", false, true, root.to_str());

    let mut resume = h.continuation(&failed.id, "read-only downgrade");
    resume.permission = Some(PermissionMode::ReadOnly);
    let downgraded = h.client.resume(&resume).await.unwrap();
    let downgraded = h.finished(&downgraded.id).await;
    assert_eq!(downgraded.state, TaskState::Succeeded, "{downgraded:?}");
    assert_eq!(downgraded.provider_session_id, first.provider_session_id);
    check_turn(&downgraded, "read-only", false, true, None);

    settings.clis[index].deepseek_sandbox.writable_roots.clear();
    let mut settings = h.client.save_settings(&settings).await.unwrap();
    let next = h
        .client
        .resume(&h.continuation(&downgraded.id, "workspace defaults"))
        .await
        .unwrap();
    let next = h.finished(&next.id).await;
    assert_eq!(next.state, TaskState::Succeeded, "{next:?}");
    check_turn(&next, "workspace-write", false, false, None);

    std::fs::remove_file(h.workspace.join("fixture-harness-native-permissions")).unwrap();
    settings.clis[index].auto_review = true;
    let mut settings = h.client.save_settings(&settings).await.unwrap();
    let rejected = h
        .client
        .resume(&h.continuation(&next.id, "unavailable native permissions"))
        .await
        .unwrap();
    let rejected = h.finished(&rejected.id).await;
    assert_eq!(rejected.state, TaskState::Failed);
    assert!(rejected.resolved_model.is_none());

    settings.clis[index].auto_review = false;
    h.client.save_settings(&settings).await.unwrap();
    let default = h
        .client
        .resume(&h.continuation(&rejected.id, "resume without native auto"))
        .await
        .unwrap();
    let default = h.finished(&default.id).await;
    assert_eq!(default.state, TaskState::Succeeded, "{default:?}");
    check_turn(&default, "workspace-write", false, false, None);
    h.close().await;
}

#[tokio::test]
async fn cancelling_during_deepseek_configuration_export_stops_the_subprocess() {
    let harness = Harness::new().await;
    std::fs::write(harness.workspace.join("fixture-block-config-export"), b"").unwrap();
    let heartbeat = harness.workspace.join("fixture-config-heartbeat");
    let mut request = harness.request("must not start");
    request.cli_id = Some(CliId::Deepseek);
    let started = harness.client.start(&request).await.unwrap();
    tokio::time::timeout(Duration::from_secs(4), async {
        while !heartbeat.is_file() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        harness.client.task(&started.id).await.unwrap().state,
        TaskState::Starting
    );
    harness.client.cancel(&started.id).await.unwrap();
    assert_eq!(
        harness.finished(&started.id).await.state,
        TaskState::Cancelled
    );
    tokio::time::sleep(Duration::from_millis(60)).await;
    let written = std::fs::metadata(&heartbeat).unwrap().len();
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(std::fs::metadata(&heartbeat).unwrap().len(), written);
    assert!(!harness.workspace.join("fixture-args.json").exists());
    harness.close().await;
}

#[tokio::test]
async fn deepseek_refreshes_native_defaults_on_resume_and_rejects_broken_configuration() {
    let harness = Harness::new().await;
    let mut request = harness.request("first default");
    request.cli_id = Some(CliId::Deepseek);
    let first = harness.client.start(&request).await.unwrap();
    let first = harness.finished(&first.id).await;
    assert_eq!(first.state, TaskState::Succeeded);
    assert_eq!(
        first.resolved_model.as_deref(),
        Some("deepseek-official/deepseek-flash")
    );
    assert_eq!(first.resolved_reasoning_effort.as_deref(), Some("max"));
    assert_eq!(first.model, None);
    assert_eq!(first.reasoning_effort, None);
    let runtime_path = harness.workspace.join("fixture-harness-runtime.yml");
    assert_deepseek_patch(
        &harness.workspace,
        "deepseek-official",
        "deepseek-flash",
        Some("max"),
    );
    let original = std::fs::read(&runtime_path).unwrap();
    let mut web: serde_yaml_ng::Value = serde_yaml_ng::from_slice(&original).unwrap();
    assert_eq!(web[0]["config"]["provider"], "deepseek-official");
    let model = web[0]["config"]["model"].clone();
    let mut latest_id = first.id.clone();
    for (provider, effort) in [("deepseek-account", "high"), ("third-party", "low")] {
        web[0]["config"]["provider"] = provider.into();
        web[0]["config"]["reasoningEffort"] = effort.into();
        web[3]["config"] = serde_yaml_ng::from_str("providers:\n  third-party:\n    baseUrl: https://third-party.example/anthropic\n    apiKeyEnv: THIRD_PARTY_REFERENCE\n    models:\n      - id: deepseek-flash\n").unwrap();
        std::fs::write(
            harness.workspace.join("fixture-harness-web.yml"),
            serde_yaml_ng::to_string(&web).unwrap(),
        )
        .unwrap();
        let resumed = harness
            .client
            .resume(&harness.continuation(&latest_id, "next default"))
            .await
            .unwrap();
        let resumed = harness.finished(&resumed.id).await;
        assert_eq!(resumed.state, TaskState::Succeeded);
        assert_eq!(resumed.provider_session_id, first.provider_session_id);
        assert_eq!(
            resumed.resolved_model.as_deref(),
            Some(format!("{provider}/deepseek-flash").as_str())
        );
        assert_eq!(resumed.resolved_reasoning_effort.as_deref(), Some(effort));
        assert_eq!(resumed.model, None);
        assert_eq!(resumed.reasoning_effort, None);
        latest_id = resumed.id;
        let actual: serde_yaml_ng::Value =
            serde_yaml_ng::from_slice(&std::fs::read(&runtime_path).unwrap()).unwrap();
        assert_eq!(actual[0]["config"], web[0]["config"]);
        assert_eq!(actual[0]["config"]["model"], model);
        assert_eq!(actual[3]["config"], web[3]["config"]);
        assert_deepseek_patch(&harness.workspace, provider, "deepseek-flash", Some(effort));
    }
    let mut continuation = harness.continuation(&latest_id, "override defaults");
    continuation.model = Some("deepseek-account/deepseek-flash".into());
    continuation.reasoning_effort = Some("max".into());
    let overridden = harness.client.resume(&continuation).await.unwrap();
    let overridden = harness.finished(&overridden.id).await;
    assert_eq!(overridden.state, TaskState::Succeeded, "{overridden:?}");
    assert_eq!(overridden.provider_session_id, first.provider_session_id);
    assert_eq!(overridden.session_id, first.session_id);
    assert_eq!(overridden.model, continuation.model);
    assert_eq!(overridden.reasoning_effort, continuation.reasoning_effort);
    assert_eq!(overridden.resolved_model, continuation.model);
    assert_eq!(
        overridden.resolved_reasoning_effort,
        continuation.reasoning_effort
    );
    assert_deepseek_patch(
        &harness.workspace,
        "deepseek-account",
        "deepseek-flash",
        Some("max"),
    );
    let resumed = harness
        .client
        .resume(&harness.continuation(&overridden.id, "restore defaults"))
        .await
        .unwrap();
    let resumed = harness.finished(&resumed.id).await;
    assert_eq!(resumed.state, TaskState::Succeeded, "{resumed:?}");
    assert_eq!(resumed.provider_session_id, first.provider_session_id);
    assert_eq!(resumed.session_id, first.session_id);
    assert_eq!(
        resumed.resolved_model.as_deref(),
        Some("third-party/deepseek-flash")
    );
    assert_eq!(resumed.resolved_reasoning_effort.as_deref(), Some("low"));
    assert_deepseek_patch(
        &harness.workspace,
        "third-party",
        "deepseek-flash",
        Some("low"),
    );

    std::fs::write(harness.workspace.join("fixture-harness-web.yml"), "[]\n").unwrap();
    std::fs::remove_file(harness.workspace.join("fixture-args.json")).unwrap();
    let failed = harness.client.start(&request).await.unwrap();
    let failed = harness.finished(&failed.id).await;
    assert_eq!(failed.state, TaskState::Failed);
    assert!(failed.error.unwrap().contains("agent-default-model"));
    assert!(!harness.workspace.join("fixture-args.json").exists());
    assert!(
        std::fs::read_dir(harness.dir.path().join("data"))
            .unwrap()
            .all(|entry| !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".pivor-deepseek-"))
    );
    harness.close().await;
}

#[tokio::test]
async fn hermes_exposes_native_permissions_and_distinguishes_detached_work() {
    let harness = Harness::new().await;
    let status = harness
        .client
        .clis()
        .await
        .unwrap()
        .into_iter()
        .find(|cli| cli.config.id == CliId::Hermes)
        .unwrap();
    assert!(!status.capabilities.cancellation);
    assert!(status.capabilities.resume);
    let mut settings = harness.client.settings().await.unwrap();
    let index = settings
        .clis
        .iter()
        .position(|cli| cli.id == CliId::Hermes)
        .unwrap();
    settings.clis[index].permission = PermissionMode::ReadOnly;
    assert_eq!(
        harness
            .client
            .save_settings(&settings)
            .await
            .unwrap_err()
            .code,
        "unsupported_permission"
    );
    settings.clis[index].permission = PermissionMode::AllowEdits;
    settings.clis[index].model = Some("custom/model".into());
    harness.client.save_settings(&settings).await.unwrap();
    let mut request = harness.request("--yolo --resume=other\nKeep the original text");
    request.cli_id = Some(CliId::Hermes);
    let started = harness.client.start(&request).await.unwrap();
    assert_eq!(
        harness.finished(&started.id).await.state,
        TaskState::Succeeded
    );
    let args: Vec<String> = serde_json::from_slice(
        &std::fs::read(harness.workspace.join("fixture-args.json")).unwrap(),
    )
    .unwrap();
    assert!(
        args.windows(2)
            .any(|pair| pair == ["--model", "custom/model"])
    );
    assert_eq!(args.last(), Some(&format!("--query={}", request.prompt)));
    assert!(
        !args
            .iter()
            .any(|arg| arg == "--yolo" || arg == "--safe-mode")
    );
    for (prompt, state) in [
        ("reported-failure", TaskState::Failed),
        ("nonzero", TaskState::Failed),
        ("missing-end", TaskState::Interrupted),
        ("detached", TaskState::Interrupted),
    ] {
        request.prompt = prompt.into();
        let started = harness.client.start(&request).await.unwrap();
        let result = harness.finished(&started.id).await;
        assert_eq!(result.state, state, "{result:?}");
        if state == TaskState::Interrupted {
            assert!(
                result
                    .error
                    .as_deref()
                    .unwrap()
                    .contains("gateway task may still be running")
            );
            assert_eq!(
                harness
                    .client
                    .resume(&harness.continuation(&result.id, "recall"))
                    .await
                    .unwrap_err()
                    .code,
                "session_outcome_unknown"
            );
        }
    }
    request.prompt = "sleep".into();
    let started = harness.client.start(&request).await.unwrap();
    for _ in 0..100 {
        if harness.client.task(&started.id).await.unwrap().state == TaskState::Running {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        harness.client.task(&started.id).await.unwrap().state,
        TaskState::Running
    );
    let queued = harness.client.start(&request).await.unwrap();
    harness.client.cancel(&queued.id).await.unwrap();
    assert_eq!(
        harness.finished(&queued.id).await.state,
        TaskState::Cancelled
    );
    harness.client.cancel(&started.id).await.unwrap();
    assert_eq!(
        harness.finished(&started.id).await.state,
        TaskState::Interrupted
    );
    request.timeout_secs = Some(1);
    let started = harness.client.start(&request).await.unwrap();
    let result = harness.finished(&started.id).await;
    assert_eq!(result.state, TaskState::Interrupted);
    assert!(result.error.as_deref().unwrap().contains("timed out"));
    let status = harness.client.service_status().await.unwrap();
    let timed = status
        .recent_tasks
        .iter()
        .find(|task| task.id == started.id)
        .unwrap();
    assert_eq!(timed.failure_category, Some(TaskFailureCategory::Timeout));
    assert!(timed.stop_unconfirmed);
    let cancelled = status
        .recent_tasks
        .iter()
        .find(|task| task.id == queued.id)
        .unwrap();
    assert!(!cancelled.stop_unconfirmed);
    harness.close().await;
}

#[tokio::test]
async fn claude_reports_tool_steps_failures_timeout_and_process_cancellation() {
    let harness = Harness::new().await;
    let mut request = harness.request("progress");
    request.cli_id = Some(CliId::Claude);
    let started = harness.client.start(&request).await.unwrap();
    let finished = harness.finished(&started.id).await;
    assert_eq!(finished.state, TaskState::Succeeded);
    assert_eq!(finished.output, "fixture ready");
    let steps: Vec<_> = finished
        .events
        .iter()
        .flat_map(|event| &event.steps)
        .collect();
    assert!(
        steps
            .iter()
            .any(|step| step.id.as_deref() == Some("claude-tool-1")
                && step.state == ExecutionStepState::Running)
    );
    assert!(
        steps
            .iter()
            .any(|step| step.id.as_deref() == Some("claude-tool-1")
                && step.state == ExecutionStepState::Completed)
    );
    for (prompt, expected) in [
        ("reported-failure", "fixture Claude failure"),
        ("missing-end", "completion event"),
        ("nonzero", "7"),
    ] {
        request.prompt = prompt.into();
        let started = harness.client.start(&request).await.unwrap();
        let failed = harness.finished(&started.id).await;
        assert_eq!(failed.state, TaskState::Failed, "{failed:?}");
        assert!(
            failed.error.as_deref().unwrap().contains(expected),
            "{failed:?}"
        );
    }
    request.prompt = "sleep".into();
    request.timeout_secs = Some(1);
    let timed = harness.client.start(&request).await.unwrap();
    let timed = harness.finished(&timed.id).await;
    assert_eq!(timed.state, TaskState::Failed);
    assert!(timed.error.as_deref().unwrap().contains("timed out"));
    request.prompt = "descendant".into();
    request.timeout_secs = Some(10);
    let running = harness.client.start(&request).await.unwrap();
    let heartbeat = harness.workspace.join("descendant.alive");
    tokio::time::timeout(Duration::from_secs(4), async {
        while !heartbeat.is_file() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    harness.client.cancel(&running.id).await.unwrap();
    assert_eq!(
        harness.finished(&running.id).await.state,
        TaskState::Cancelled
    );
    let size = std::fs::metadata(&heartbeat).unwrap().len();
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(std::fs::metadata(heartbeat).unwrap().len(), size);
    harness.close().await;
}

#[tokio::test]
async fn stale_cli_files_are_cleaned_without_blocking_startup() {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let stale = [
        data.join(".pivor-deepseek-stale.patch.yml"),
        data.join(".pivor-output-schema-stale.json"),
    ];
    for path in &stale {
        std::fs::write(path, b"fixture").unwrap();
    }
    let collision = data.join(".pivor-deepseek-directory.patch.yml");
    std::fs::create_dir(&collision).unwrap();
    let unrelated = collision.join("keep");
    std::fs::write(&unrelated, b"keep").unwrap();
    #[cfg(unix)]
    let link = {
        let link = data.join(".pivor-deepseek-link.patch.yml");
        std::os::unix::fs::symlink(&unrelated, &link).unwrap();
        link
    };
    let server = tokio::spawn(pivor_service::serve(data.clone()));
    let client = connect(&data).await;
    assert!(stale.iter().all(|path| !path.exists()));
    assert_eq!(std::fs::read(unrelated).unwrap(), b"keep");
    #[cfg(unix)]
    assert!(link.is_symlink());
    client.shutdown().await.unwrap();
    server.await.unwrap().unwrap();
}
