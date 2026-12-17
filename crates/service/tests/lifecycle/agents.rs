use super::{adapters::assert_deepseek_patch, *};

fn preset(id: &str) -> AgentConfig {
    AgentConfig {
        id: AgentId(id.into()),
        name: id.into(),
        description: None,
        cli_id: CliId::Codex,
        enabled: true,
        model: None,
        reasoning_effort: None,
        permission: None,
        worktree: None,
        instructions: None,
    }
}

fn start_request(h: &Harness, id: &str, prompt: &str) -> StartTaskRequest {
    StartTaskRequest {
        cli_id: None,
        agent_id: Some(AgentId(id.into())),
        ..h.request(prompt)
    }
}

async fn run(h: &Harness, request: &StartTaskRequest) -> TaskRecord {
    let receipt = h.client.start(request).await.unwrap();
    let task = h.finished(&receipt.id).await;
    assert_eq!(task.state, TaskState::Succeeded, "{:?}", task.error);
    task
}

async fn resume(h: &Harness, request: &ResumeTaskRequest) -> TaskRecord {
    let receipt = h.client.resume(request).await.unwrap();
    let task = h.finished(&receipt.id).await;
    assert_eq!(task.state, TaskState::Succeeded, "{:?}", task.error);
    task
}

fn stored_request(h: &Harness, task: &TaskRecord) -> Value {
    let db = rusqlite::Connection::open(h.dir.path().join("data/pivor.sqlite3")).unwrap();
    let stored: String = db
        .query_row("SELECT request FROM tasks WHERE id=?1", [&task.id], |row| {
            row.get(0)
        })
        .unwrap();
    serde_json::from_str(&stored).unwrap()
}

#[tokio::test]
async fn agent_targets_are_exclusive_and_report_http_errors() {
    let h = Harness::new().await;
    let mut settings = h.client.settings().await.unwrap();
    settings.agents.push(AgentConfig {
        enabled: false,
        ..preset("agt_off")
    });
    h.client.save_settings(&settings).await.unwrap();
    assert!(h.client.agents().await.unwrap().is_empty());
    let source = run(&h, &h.request("source")).await;
    let discovery: Discovery =
        serde_json::from_slice(&std::fs::read(h.dir.path().join("data/runtime.json")).unwrap())
            .unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    for (target, status, code) in [
        (json!({}), 400, "invalid_request"),
        (
            json!({"cli_id":"codex","agent_id":"agt_off"}),
            400,
            "invalid_request",
        ),
        (json!({"agent_id":"agt_off"}), 409, "agent_disabled"),
        (json!({"agent_id":"agt_missing"}), 404, "agent_not_found"),
    ] {
        let mut start = target.clone();
        start["cwd"] = json!(h.workspace);
        start["prompt"] = json!("run");
        let mut handoff = target;
        handoff["source_task_id"] = json!(source.id);
        handoff["prompt"] = json!("review");
        for (suffix, body) in [
            (String::new(), start),
            (format!("/{}/handoff", source.id), handoff),
        ] {
            let response = client
                .post(format!("{}/api/v1/tasks{suffix}", discovery.endpoint))
                .bearer_auth(&discovery.token)
                .json(&body)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status().as_u16(), status);
            assert_eq!(response.json::<Value>().await.unwrap()["code"], code);
        }
    }
    assert_eq!(h.client.tasks().await.unwrap().len(), 1);
    h.close().await;
}

#[tokio::test]
async fn presets_merge_per_field_with_cli_defaults_and_enforce_final_capabilities() {
    let h = Harness::new().await;
    let mut settings = h.client.settings().await.unwrap();
    let cli = &mut settings.clis[0];
    cli.model = Some("fixture-fast".into());
    cli.reasoning_effort = Some("low".into());
    cli.permission = PermissionMode::AllowEdits;
    let mut agent = preset("agt_review");
    agent.model = Some("fixture-deep".into());
    agent.reasoning_effort = Some("turbo".into());
    agent.permission = Some(PermissionMode::ReadOnly);
    settings.agents = vec![agent, preset("agt_inherit")];
    settings = h.client.save_settings(&settings).await.unwrap();
    let agents = h.client.agents().await.unwrap();
    assert_eq!(agents.len(), 2);
    assert_eq!(agents[0].model.as_deref(), Some("fixture-deep"));
    assert_eq!(agents[0].permission, PermissionMode::ReadOnly);
    assert_eq!(agents[0].permission_limit, PermissionMode::AllowEdits);
    assert_eq!(agents[1].model, settings.clis[0].model);
    assert!(
        h.client.clis().await.unwrap()[0]
            .capabilities
            .reasoning_efforts
            .is_empty()
    );
    let mut request = start_request(&h, "agt_review", "review");
    let task = run(&h, &request).await;
    assert_eq!(task.model, settings.agents[0].model);
    assert_eq!(task.reasoning_effort, settings.agents[0].reasoning_effort);
    assert_eq!(task.permission, Some(PermissionMode::ReadOnly));
    assert_eq!(
        task.permission_context.unwrap().source,
        PermissionSource::Agent
    );

    request.model = Some("fixture-fast".into());
    assert_eq!(
        h.client.start(&request).await.unwrap_err().code,
        "unsupported_reasoning_effort"
    );
    request.reasoning_effort = Some("high".into());
    request.permission = Some(PermissionMode::AllowEdits);
    let task = run(&h, &request).await;
    assert_eq!(task.model, request.model);
    assert_eq!(task.reasoning_effort, request.reasoning_effort);
    assert_eq!(task.permission, request.permission);
    let context = task.permission_context.unwrap();
    assert_eq!(context.source, PermissionSource::Request);
    assert_eq!(context.agent_permission, Some(PermissionMode::ReadOnly));

    let task = run(&h, &start_request(&h, "agt_inherit", "inherit")).await;
    assert_eq!(task.model, settings.clis[0].model);
    assert_eq!(task.reasoning_effort, settings.clis[0].reasoning_effort);
    assert_eq!(
        task.permission_context.unwrap().source,
        PermissionSource::Settings
    );
    settings.agents[0].permission = Some(PermissionMode::AllowEdits);
    settings = h.client.save_settings(&settings).await.unwrap();
    settings.clis[0].permission = PermissionMode::ReadOnly;
    h.client.save_settings(&settings).await.unwrap();
    assert!(!h.client.agents().await.unwrap()[0].available);
    request.permission = None;
    assert_eq!(
        h.client.start(&request).await.unwrap_err().code,
        "permission_escalation_denied"
    );
    request.permission = Some(PermissionMode::ReadOnly);
    assert_eq!(run(&h, &request).await.permission, request.permission);
    h.close().await;
}

#[tokio::test]
async fn queue_freezes_instructions_and_identity_but_retries_use_the_original_request() {
    let h = Harness::new().await;
    let mut settings = h.client.settings().await.unwrap();
    let mut agent = preset("agt_freeze");
    settings.max_concurrent_tasks = 1;
    agent.name = "初版".into();
    agent.instructions = Some("仅限首轮 ${HOME}".into());
    agent.model = Some("fixture-fast".into());
    settings.agents.push(agent);
    settings = h.client.save_settings(&settings).await.unwrap();
    let blocker = h.client.start(&h.request("sleep")).await.unwrap();
    wait_until_running(&h.client, &blocker.id).await;
    std::fs::write(h.workspace.join("notes.txt"), "test").unwrap();
    let mut request = start_request(&h, "agt_freeze", "only the prompt");
    request.files = Some(vec!["./notes.txt".into(), "notes.txt".into()]);
    request.idempotency_key = Some("freeze".into());
    let queued = h.client.start(&request).await.unwrap();
    assert_eq!(queued.state, TaskState::Queued);
    let stored = stored_request(&h, &queued);
    assert_eq!(stored["agent_id"], "agt_freeze");
    assert_eq!(stored["files"], json!(["notes.txt"]));
    for field in [
        "cli_id",
        "model",
        "instructions",
        "revision",
        "agent_name",
        "permission",
        "worktree",
    ] {
        assert!(stored.get(field).is_none());
    }
    settings.agents[0].name = "新版".into();
    settings.agents[0].instructions = Some("禁止注入新版".into());
    settings.agents[0].model = Some("fixture-deep".into());
    settings = h.client.save_settings(&settings).await.unwrap();
    request.files = Some(vec!["notes.txt".into()]);
    assert_eq!(h.client.start(&request).await.unwrap().id, queued.id);
    h.client.cancel(&blocker.id).await.unwrap();
    let task = h.finished(&queued.id).await;
    assert_eq!(task.state, TaskState::Succeeded);
    assert_eq!(task.agent_name.as_deref(), Some("初版"));
    assert_eq!(task.model.as_deref(), Some("fixture-fast"));
    assert_eq!(task.prompt, request.prompt);
    let input = fixture_arguments(&h.workspace).pop().unwrap();
    assert!(input.starts_with("Agent instructions:\n仅限首轮 ${HOME}\n\nReference files"));
    assert!(input.ends_with("Task instructions:\nonly the prompt"));
    let turn = resume(&h, &h.continuation(&task.id, "continue")).await;
    assert_eq!(turn.agent_name.as_deref(), Some("新版"));
    assert_eq!(turn.model.as_deref(), Some("fixture-deep"));
    assert_eq!(fixture_arguments(&h.workspace).last().unwrap(), "continue");
    settings.agents[0].enabled = false;
    settings = h.client.save_settings(&settings).await.unwrap();
    assert_eq!(h.client.start(&request).await.unwrap().id, queued.id);
    settings.agents.clear();
    h.client.save_settings(&settings).await.unwrap();
    let replay = h.client.start(&request).await.unwrap();
    assert_eq!(replay.id, queued.id);
    assert_eq!(replay.dispatch_created, Some(false));
    request.agent_id = Some(AgentId("agt_missing".into()));
    assert_eq!(
        h.client.start(&request).await.unwrap_err().code,
        "idempotency_conflict"
    );
    let sessions = h
        .client
        .sessions(&ListSessionsRequest {
            query: Some("仅限首轮".into()),
            page: None,
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(sessions.sessions.is_empty());
    h.close().await;
}

#[tokio::test]
async fn fallback_keeps_native_session_read_only_and_historical_identity() {
    let h = Harness::new().await;
    let mut settings = h.client.settings().await.unwrap();
    settings.clis[0].permission = PermissionMode::AllowEdits;
    settings.clis[0].model = Some("fixture-fast".into());
    for reason in [
        AgentFallbackReason::Disabled,
        AgentFallbackReason::Deleted,
        AgentFallbackReason::CliChanged,
    ] {
        let id = format!("agt_{reason:?}");
        let agent = AgentConfig {
            name: "原审查员".into(),
            model: Some("fixture-deep".into()),
            permission: Some(PermissionMode::ReadOnly),
            ..preset(&id)
        };
        settings.agents = vec![agent.clone()];
        settings = h.client.save_settings(&settings).await.unwrap();
        let first = run(&h, &start_request(&h, &id, "remember:history")).await;
        match reason {
            AgentFallbackReason::Disabled => settings.agents[0].enabled = false,
            AgentFallbackReason::Deleted => settings.agents.clear(),
            AgentFallbackReason::CliChanged => settings.agents[0].cli_id = CliId::Claude,
        }
        settings = h.client.save_settings(&settings).await.unwrap();
        let mut next = h.continuation(&first.id, "recall");
        next.idempotency_key = Some(id.clone());
        let fallback = resume(&h, &next).await;
        assert_eq!(fallback.agent_fallback_reason, Some(reason));
        assert_eq!(fallback.agent_id, None);
        assert_eq!(fallback.agent_name, None);
        assert_eq!(fallback.cli_id, first.cli_id);
        assert_eq!(fallback.provider_session_id, first.provider_session_id);
        assert_eq!(fallback.session_id, first.session_id);
        assert_eq!(fallback.output, "history");
        assert_eq!(fallback.model, settings.clis[0].model);
        assert_eq!(fallback.permission, Some(PermissionMode::ReadOnly));
        assert_eq!(
            fallback.permission_context.as_ref().unwrap().source,
            PermissionSource::ResumeFallback
        );

        settings.agents = vec![agent];
        settings = h.client.save_settings(&settings).await.unwrap();
        assert_eq!(h.client.resume(&next).await.unwrap().id, fallback.id);
        let direct = resume(&h, &h.continuation(&fallback.id, "recall")).await;
        assert_eq!(direct.agent_id, None);
        assert_eq!(direct.agent_fallback_reason, None);
        assert_eq!(
            direct.permission_context.unwrap().source,
            PermissionSource::Settings
        );
        assert_eq!(direct.permission, Some(PermissionMode::AllowEdits));

        let mut filters = ListSessionsRequest {
            cli_id: Some(CliId::Codex),
            agent_id: first.agent_id.clone(),
            page: None,
            ..Default::default()
        };
        let list = h.client.sessions(&filters).await.unwrap();
        assert_eq!(list.sessions.len(), 1);
        let summary = &list.sessions[0];
        assert_eq!(summary.agent_id, first.agent_id);
        assert_eq!(summary.agent_name, first.agent_name);
        assert_eq!(summary.latest_task_id, direct.id);
        assert_eq!(summary.task_count, 3);
        filters.cli_id = Some(CliId::Claude);
        assert!(
            h.client
                .sessions(&filters)
                .await
                .unwrap()
                .sessions
                .is_empty()
        );
        let detail = h
            .client
            .session(&GetSessionRequest {
                session_id: first.session_id.clone(),
                cursor: None,
                limit: None,
            })
            .await
            .unwrap();
        assert_eq!(detail.tasks[0].agent_id, first.agent_id);
        assert_eq!(detail.tasks[0].agent_name, first.agent_name);
        assert_eq!(detail.tasks[1].agent_fallback_reason, Some(reason));
        assert_eq!(detail.tasks[1].agent_id, None);
        assert_eq!(detail.tasks[2].agent_id, None);
        let status = h.client.service_status().await.unwrap();
        let activity = status
            .recent_tasks
            .iter()
            .find(|item| item.id == first.id)
            .unwrap();
        assert_eq!(activity.agent_id, first.agent_id);
        assert_eq!(activity.agent_name, first.agent_name);
    }
    h.close().await;
}

#[tokio::test]
async fn same_cli_handoff_is_read_only_and_uses_only_target_instructions() {
    let h = Harness::new().await;
    let mut settings = h.client.settings().await.unwrap();
    settings.clis[0].permission = PermissionMode::AllowEdits;
    settings.agents = vec![
        AgentConfig {
            instructions: Some("SOURCE_ROLE".into()),
            ..preset("agt_source")
        },
        AgentConfig {
            instructions: Some("TARGET_ROLE".into()),
            permission: Some(PermissionMode::AllowEdits),
            worktree: Some(true),
            ..preset("agt_target")
        },
    ];
    settings = h.client.save_settings(&settings).await.unwrap();
    let first = run(&h, &start_request(&h, "agt_source", "source question")).await;
    settings.agents.remove(0);
    settings = h.client.save_settings(&settings).await.unwrap();
    let handoff: HandoffTaskRequest = serde_json::from_value(json!({
        "source_task_id":first.id, "agent_id":"agt_target", "prompt":"review",
        "include_prompt":true, "idempotency_key":"review"
    }))
    .unwrap();
    let receipt = h.client.handoff(&handoff).await.unwrap();
    let target = h.finished(&receipt.id).await;
    assert_eq!(target.state, TaskState::Succeeded);
    assert_eq!(target.cli_id, first.cli_id);
    assert_ne!(target.session_id, first.session_id);
    assert_eq!(target.agent_id, handoff.agent_id);
    assert_eq!(target.worktree_path, None);
    let origin = target.handoff.as_ref().unwrap();
    assert_eq!(origin.source_agent_id, first.agent_id);
    assert_eq!(origin.source_agent_name, first.agent_name);
    assert_eq!(target.permission, Some(PermissionMode::ReadOnly));
    let context = target.permission_context.as_ref().unwrap();
    assert_eq!(context.source, PermissionSource::HandoffDefault);
    assert_eq!(context.agent_permission, Some(PermissionMode::AllowEdits));
    assert_eq!(target.prompt, "review");
    assert_eq!(
        stored_request(&h, &target),
        json!({
            "source_task_id":first.id, "agent_id":"agt_target", "prompt":"review",
            "include_prompt":true, "idempotency_key":"review"
        })
    );
    let input = fixture_arguments(&h.workspace).pop().unwrap();
    assert!(input.starts_with("Agent instructions:\nTARGET_ROLE\n\nPivor handoff reference"));
    assert!(input.contains("source question"));
    assert!(!input.contains("SOURCE_ROLE"));
    assert!(input.ends_with("Task instructions:\nreview"));
    let read = resume(&h, &h.continuation(&target.id, "read")).await;
    assert_eq!(read.permission, Some(PermissionMode::ReadOnly));
    assert_eq!(fixture_arguments(&h.workspace).last().unwrap(), "read");
    let mut write = h.continuation(&read.id, "write");
    write.permission = Some(PermissionMode::AllowEdits);
    let write = resume(&h, &write).await;
    assert_eq!(write.permission, Some(PermissionMode::AllowEdits));
    settings.agents.clear();
    h.client.save_settings(&settings).await.unwrap();
    let fallback = resume(&h, &h.continuation(&write.id, "read")).await;
    assert_eq!(
        fallback.agent_fallback_reason,
        Some(AgentFallbackReason::Deleted)
    );
    assert_eq!(fallback.permission, Some(PermissionMode::ReadOnly));
    assert_eq!(
        fallback.permission_context.unwrap().source,
        PermissionSource::HandoffDefault
    );
    assert_eq!(h.client.handoff(&handoff).await.unwrap().id, target.id);
    h.close().await;
}

#[tokio::test]
async fn worktree_preference_is_tristate_and_fallback_reuses_the_checkout() {
    let h = Harness::new().await;
    let mut settings = h.client.settings().await.unwrap();
    settings.clis[0].permission = PermissionMode::AllowEdits;
    settings.agents = vec![AgentConfig {
        worktree: Some(true),
        ..preset("agt_tree")
    }];
    settings = h.client.save_settings(&settings).await.unwrap();
    let mut request = start_request(&h, "agt_tree", "worktree");
    assert_eq!(
        h.client.start(&request).await.unwrap_err().code,
        "invalid_worktree"
    );
    initialize_git_repository(&h.workspace);
    request.worktree = Some(false);
    assert!(run(&h, &request).await.worktree_path.is_none());
    request.worktree = None;
    let forced = run(&h, &request).await;
    assert!(forced.worktree_path.is_some());
    settings.default_worktree = true;
    settings.agents[0].worktree = Some(false);
    settings = h.client.save_settings(&settings).await.unwrap();
    assert!(run(&h, &request).await.worktree_path.is_none());
    settings.agents[0].worktree = None;
    settings = h.client.save_settings(&settings).await.unwrap();
    assert!(run(&h, &request).await.worktree_path.is_some());
    settings.agents.clear();
    h.client.save_settings(&settings).await.unwrap();
    let next = resume(&h, &h.continuation(&forced.id, "continue")).await;
    assert_eq!(
        next.agent_fallback_reason,
        Some(AgentFallbackReason::Deleted)
    );
    assert_eq!(next.worktree_path, forced.worktree_path);
    assert_eq!(next.execution_cwd, forced.execution_cwd);
    assert_eq!(next.worktree_branch, forced.worktree_branch);
    assert_eq!(
        next.permission_context.unwrap().source,
        PermissionSource::Settings
    );
    h.close().await;
}

#[tokio::test]
async fn zcode_agent_resumes_ignore_presets_but_reject_explicit_model_changes() {
    let h = Harness::new().await;
    let mut settings = h.client.settings().await.unwrap();
    settings.agents = vec![AgentConfig {
        cli_id: CliId::Zcode,
        ..preset("agt_zcode")
    }];
    settings = h.client.save_settings(&settings).await.unwrap();
    let first = run(&h, &start_request(&h, "agt_zcode", "remember:zcode")).await;
    settings.agents[0].model = Some("GLM-5.3".into());
    settings.agents[0].reasoning_effort = Some("high".into());
    h.client.save_settings(&settings).await.unwrap();
    let mut request = h.continuation(&first.id, "recall");
    request.reasoning_effort = Some("low".into());
    assert_eq!(
        h.client.resume(&request).await.unwrap_err().code,
        "unsupported_capability"
    );
    request.reasoning_effort = None;
    let next = resume(&h, &request).await;
    assert_eq!(next.agent_id, first.agent_id);
    assert_eq!(next.model, None);
    assert_eq!(next.reasoning_effort, None);
    assert_eq!(next.output, "zcode");
    h.close().await;
}

#[tokio::test]
async fn deepseek_agent_uses_task_overrides_then_agent_cli_and_native_defaults() {
    let h = Harness::new().await;
    let mut settings = h.client.settings().await.unwrap();
    let cli = settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Deepseek)
        .unwrap();
    cli.model = Some("deepseek-account/deepseek-flash".into());
    cli.reasoning_effort = Some("high".into());
    let mut agent = AgentConfig {
        cli_id: CliId::Deepseek,
        model: Some("custom/deepseek-flash".into()),
        reasoning_effort: Some("medium".into()),
        ..preset("agt_deepseek")
    };
    settings.agents = vec![agent.clone()];
    settings = h.client.save_settings(&settings).await.unwrap();
    let listed = h.client.agents().await.unwrap();
    assert_eq!(listed[0].model, agent.model);
    assert_eq!(listed[0].reasoning_effort, agent.reasoning_effort);

    let mut request = start_request(&h, "agt_deepseek", "remember:agent settings");
    request.model = Some("deepseek-official/deepseek-flash".into());
    request.reasoning_effort = Some("low".into());
    let first = run(&h, &request).await;
    assert_eq!(first.agent_id, Some(agent.id.clone()));
    assert_eq!(first.model, request.model);
    assert_eq!(first.reasoning_effort, request.reasoning_effort);
    assert_deepseek_patch(
        &h.workspace,
        "deepseek-official",
        "deepseek-flash",
        Some("low"),
    );

    let preset_turn = resume(&h, &h.continuation(&first.id, "recall")).await;
    assert_eq!(preset_turn.agent_id, first.agent_id);
    assert_eq!(preset_turn.model, agent.model);
    assert_eq!(preset_turn.reasoning_effort, agent.reasoning_effort);
    assert_deepseek_patch(&h.workspace, "custom", "deepseek-flash", Some("medium"));

    agent.model = None;
    agent.reasoning_effort = None;
    settings.agents[0] = agent;
    settings = h.client.save_settings(&settings).await.unwrap();
    let inherited = resume(&h, &h.continuation(&preset_turn.id, "recall")).await;
    assert_eq!(
        inherited.model.as_deref(),
        Some("deepseek-account/deepseek-flash")
    );
    assert_eq!(inherited.reasoning_effort.as_deref(), Some("high"));
    assert_deepseek_patch(
        &h.workspace,
        "deepseek-account",
        "deepseek-flash",
        Some("high"),
    );

    let cli = settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Deepseek)
        .unwrap();
    cli.model = None;
    cli.reasoning_effort = None;
    h.client.save_settings(&settings).await.unwrap();
    let native = resume(&h, &h.continuation(&inherited.id, "recall")).await;
    assert_eq!(native.agent_id, first.agent_id);
    assert_eq!(native.provider_session_id, first.provider_session_id);
    assert_eq!(native.session_id, first.session_id);
    assert_eq!(native.output, "agent settings");
    assert_eq!(native.model, None);
    assert_eq!(native.reasoning_effort, None);
    assert_eq!(
        native.resolved_model.as_deref(),
        Some("deepseek-official/deepseek-flash")
    );
    assert_eq!(native.resolved_reasoning_effort.as_deref(), Some("max"));
    assert_deepseek_patch(
        &h.workspace,
        "deepseek-official",
        "deepseek-flash",
        Some("max"),
    );
    h.close().await;
}

#[tokio::test]
async fn mcp_agent_list_is_redacted_and_compact_reports_identity_and_fallback() {
    let h = Harness::new().await;
    let mut settings = h.client.settings().await.unwrap();
    settings.clis[0].permission = PermissionMode::AllowEdits;
    settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Claude)
        .unwrap()
        .enabled = false;
    settings.agents = vec![
        AgentConfig {
            instructions: Some("PRIVATE_ROLE".into()),
            permission: Some(PermissionMode::ReadOnly),
            ..preset("agt_live")
        },
        AgentConfig {
            cli_id: CliId::Claude,
            ..preset("agt_unavailable")
        },
        AgentConfig {
            enabled: false,
            ..preset("agt_hidden")
        },
    ];
    settings = h.client.save_settings(&settings).await.unwrap();
    let mcp = h.mcp().await;
    let listed = mcp
        .call_tool(CallToolRequestParams::new("agent_list"))
        .await
        .unwrap();
    let text = &listed.content[0].as_text().unwrap().text;
    assert!(!text.contains("PRIVATE_ROLE"));
    assert!(!text.contains("executable"));
    assert!(!text.contains("codex_sandbox"));
    assert!(!text.contains("agt_hidden"));
    let agents: Vec<AgentStatus> = serde_json::from_str(text).unwrap();
    assert_eq!(agents.len(), 2);
    assert!(agents[0].available && agents[0].has_instructions);
    assert!(!agents[1].available);
    assert!(agents[1].unavailable_reason.is_some());
    let call = async |name: &'static str, args: Value| {
        let response = mcp
            .call_tool(
                CallToolRequestParams::new(name).with_arguments(args.as_object().unwrap().clone()),
            )
            .await
            .unwrap();
        assert_ne!(response.is_error, Some(true), "{response:?}");
        response.structured_content.unwrap()
    };
    let start = call(
        "task_start",
        json!({
            "agent_id":"agt_live","cwd":h.workspace,"prompt":"start","response_mode":"compact"
        }),
    )
    .await;
    assert_eq!(start["agent_id"], "agt_live");
    assert_eq!(start["agent_name"], "agt_live");
    assert_eq!(start["permission_source"], "agent");
    let first = h.finished(start["id"].as_str().unwrap()).await;
    for tool in ["task_status", "task_wait", "task_result"] {
        let page = call(tool, json!({"task_id":first.id,"response_mode":"compact"})).await;
        assert_eq!(page["agent_id"], "agt_live");
        assert_eq!(page["agent_name"], "agt_live");
        assert_eq!(page["permission_source"], "agent");
    }
    settings.agents.clear();
    h.client.save_settings(&settings).await.unwrap();
    let continued = call(
        "task_resume",
        json!({
            "task_id":first.id,"prompt":"resume","response_mode":"compact"
        }),
    )
    .await;
    assert!(continued.get("agent_id").is_none());
    assert_eq!(continued["agent_fallback_reason"], "deleted");
    assert_eq!(continued["permission_source"], "resume_fallback");
    let turn = h.finished(continued["id"].as_str().unwrap()).await;
    let full = call("task_result", json!({"task_id":turn.id})).await;
    assert_eq!(full["agent_fallback_reason"], "deleted");
    let sessions = call(
        "session_list",
        json!({"agent_id":"agt_live","cli_id":"codex"}),
    )
    .await;
    assert_eq!(sessions["sessions"][0]["agent_id"], "agt_live");
    let detail = call("session_get", json!({"session_id":first.session_id})).await;
    assert_eq!(detail["tasks"][1]["agent_fallback_reason"], "deleted");
    mcp.cancel().await.unwrap();
    h.close().await;
}

#[tokio::test]
async fn explicit_resume_overrides_current_agent_and_read_only_fallback() {
    let h = Harness::new().await;
    let mut settings = h.client.settings().await.unwrap();
    settings.clis[0].permission = PermissionMode::AllowEdits;
    settings.agents = vec![AgentConfig {
        model: Some("fixture-deep".into()),
        reasoning_effort: Some("turbo".into()),
        permission: Some(PermissionMode::ReadOnly),
        ..preset("agt_override")
    }];
    settings = h.client.save_settings(&settings).await.unwrap();
    let first = run(&h, &start_request(&h, "agt_override", "remember:overrides")).await;
    let mut second = h.continuation(&first.id, "recall");
    second.model = Some("fixture-fast".into());
    second.reasoning_effort = Some("low".into());
    let task = resume(&h, &second).await;
    assert_eq!(task.model, second.model);
    assert_eq!(task.reasoning_effort, second.reasoning_effort);
    assert_eq!(task.agent_id, first.agent_id);
    assert_eq!(task.permission, Some(PermissionMode::ReadOnly));
    settings.agents.clear();
    h.client.save_settings(&settings).await.unwrap();
    let mut request = h.continuation(&task.id, "recall");
    request.permission = Some(PermissionMode::AllowEdits);
    let fallback = resume(&h, &request).await;
    assert_eq!(fallback.permission, request.permission);
    assert_eq!(
        fallback.permission_context.unwrap().source,
        PermissionSource::Request
    );
    assert_eq!(
        fallback.agent_fallback_reason,
        Some(AgentFallbackReason::Deleted)
    );
    assert_eq!(fallback.output, "overrides");
    h.close().await;
}
