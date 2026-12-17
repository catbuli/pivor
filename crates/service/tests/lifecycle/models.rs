use super::{adapters::assert_deepseek_patch, *};

#[tokio::test]
async fn account_operations_require_the_current_bundled_entry() {
    let harness = Harness::new().await;
    let settings = harness.client.settings().await.unwrap();
    let official = env!("CARGO_BIN_EXE_pivor-test-agent");
    for id in [CliId::Zcode, CliId::Codex] {
        let account = CliAccountRequest {
            cli_id: id,
            resolved_path: official.into(),
        };
        let login = CliLoginRequest {
            cli_id: id,
            resolved_path: official.into(),
            provider: None,
        };
        assert_eq!(
            harness.client.cli_account(&account).await.unwrap_err().code,
            "unsupported_capability"
        );
        assert_eq!(
            harness.client.cli_login(&login).await.unwrap_err().code,
            "unsupported_capability"
        );
        assert_eq!(
            harness.client.cli_logout(&account).await.unwrap_err().code,
            "unsupported_capability"
        );
    }
    assert!(harness.client.tasks().await.unwrap().is_empty());
    assert_eq!(
        harness.client.settings().await.unwrap().revision,
        settings.revision
    );

    #[cfg(unix)]
    {
        let mut settings = settings;
        let entry = harness
            .dir
            .path()
            .join("alternate/ZCode.app/Contents/Resources/glm/zcode.cjs");
        std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
        std::fs::copy(official, &entry).unwrap();
        let launcher = harness.dir.path().join("zcode");
        std::os::unix::fs::symlink(&entry, &launcher).unwrap();
        settings
            .clis
            .iter_mut()
            .find(|cli| cli.id == CliId::Zcode)
            .unwrap()
            .executable = launcher.display().to_string();
        settings = harness.client.save_settings(&settings).await.unwrap();
        let mut request = CliLoginRequest {
            cli_id: CliId::Zcode,
            provider: Some("bigmodel".into()),
            resolved_path: official.into(),
        };
        assert_eq!(
            harness.client.cli_login(&request).await.unwrap_err().code,
            "config_changed"
        );
        request.resolved_path = launcher.display().to_string();
        for provider in ["bigmodel", "zai"] {
            request.provider = Some(provider.into());
            assert_eq!(
                harness
                    .client
                    .cli_login(&request)
                    .await
                    .unwrap()
                    .model
                    .as_deref(),
                Some("GLM-5.4")
            );
        }
        request.provider = Some("--help".into());
        assert_eq!(
            harness.client.cli_login(&request).await.unwrap_err().code,
            "invalid_request"
        );
        std::fs::remove_file(&entry).unwrap();
        std::os::unix::fs::symlink(official, &entry).unwrap();
        assert_eq!(
            harness.client.cli_login(&request).await.unwrap_err().code,
            "unsupported_capability"
        );
        request.provider = Some("bigmodel".into());
        assert_eq!(
            harness.client.settings().await.unwrap().revision,
            settings.revision
        );
        assert!(harness.client.tasks().await.unwrap().is_empty());
        settings
            .clis
            .iter_mut()
            .find(|cli| cli.id == CliId::Zcode)
            .unwrap()
            .enabled = false;
        harness.client.save_settings(&settings).await.unwrap();
        assert_eq!(
            harness.client.cli_login(&request).await.unwrap_err().code,
            "cli_login_unavailable"
        );
    }
    harness.close().await;
}

#[tokio::test]
async fn reasoning_effort_overrides_are_per_round_and_part_of_idempotency() {
    let harness = Harness::new().await;
    let settings = harness.client.settings().await.unwrap();
    let mut request = harness.request("remember:effort context");
    assert!(
        serde_json::to_value(&request)
            .unwrap()
            .get("reasoning_effort")
            .is_none()
    );
    request.reasoning_effort = Some("high".to_owned());
    request.idempotency_key = Some("effort-start".into());
    let first = harness.client.start(&request).await.unwrap();
    let first = harness.finished(&first.id).await;
    assert_eq!(first.state, TaskState::Succeeded);
    assert_eq!(first.reasoning_effort, Some("high".to_owned()));
    let arguments: Vec<String> = serde_json::from_slice(
        &std::fs::read(harness.workspace.join("fixture-args.json")).unwrap(),
    )
    .unwrap();
    assert!(
        arguments
            .windows(2)
            .any(|pair| pair == ["-c", "model_reasoning_effort=\"high\""])
    );
    assert_eq!(harness.client.start(&request).await.unwrap().id, first.id);
    request.reasoning_effort = Some("low".to_owned());
    assert_eq!(
        harness.client.start(&request).await.unwrap_err().code,
        "idempotency_conflict"
    );

    let mut request = harness.continuation(&first.id, "recall");
    assert!(
        serde_json::to_value(&request)
            .unwrap()
            .get("reasoning_effort")
            .is_none()
    );
    request.reasoning_effort = Some("low".to_owned());
    request.idempotency_key = Some("effort-resume".into());
    let second = harness.client.resume(&request).await.unwrap();
    let second = harness.finished(&second.id).await;
    assert_eq!(second.reasoning_effort, Some("low".to_owned()));
    assert_eq!(second.state, TaskState::Succeeded);
    assert_eq!(second.output, "effort context");
    assert_eq!(second.provider_session_id, first.provider_session_id);
    assert_eq!(second.session_id, first.session_id);
    let arguments: Vec<String> = serde_json::from_slice(
        &std::fs::read(harness.workspace.join("fixture-args.json")).unwrap(),
    )
    .unwrap();
    assert!(
        arguments
            .windows(2)
            .any(|pair| pair == ["-c", "model_reasoning_effort=\"low\""])
    );
    assert_eq!(harness.client.resume(&request).await.unwrap().id, second.id);
    request.reasoning_effort = Some("high".to_owned());
    assert_eq!(
        harness.client.resume(&request).await.unwrap_err().code,
        "idempotency_conflict"
    );

    let third = harness
        .client
        .resume(&harness.continuation(&second.id, "recall"))
        .await
        .unwrap();
    let third = harness.finished(&third.id).await;
    assert_eq!(third.state, TaskState::Succeeded);
    assert_eq!(third.reasoning_effort, None);
    assert_eq!(third.output, "effort context");
    let arguments: Vec<String> = serde_json::from_slice(
        &std::fs::read(harness.workspace.join("fixture-args.json")).unwrap(),
    )
    .unwrap();
    assert!(
        !arguments
            .iter()
            .any(|value| value.starts_with("model_reasoning_effort="))
    );
    assert_eq!(
        serde_json::to_value(harness.client.settings().await.unwrap()).unwrap(),
        serde_json::to_value(settings).unwrap()
    );
    harness.close().await;
}

#[tokio::test]
async fn cli_model_defaults_are_frozen_and_task_parameters_take_precedence() {
    let harness = Harness::new().await;
    let catalog = harness
        .client
        .cli_models(&CliModelsRequest {
            cli_id: CliId::Codex,
            refresh: false,
            model: None,
        })
        .await
        .unwrap();
    assert_eq!(catalog.models.len(), 2);
    assert_eq!(catalog.models[1].reasoning_efforts, ["high", "turbo"]);
    assert_eq!(catalog.default_model.as_deref(), Some("fixture-fast"));
    let mut settings = harness.client.settings().await.unwrap();
    settings.max_concurrent_tasks = 1;
    settings.clis[0].model = Some("fixture-deep".into());
    settings.clis[0].reasoning_effort = Some("turbo".into());
    settings = harness.client.save_settings(&settings).await.unwrap();
    let blocker = harness
        .client
        .start(&harness.request("sleep"))
        .await
        .unwrap();
    let mut request = harness.request("remember:overrides");
    request.idempotency_key = Some("frozen-defaults".into());
    let queued = harness.client.start(&request).await.unwrap();
    assert_eq!(queued.state, TaskState::Queued);
    assert_eq!(queued.model.as_deref(), Some("fixture-deep"));
    assert_eq!(queued.reasoning_effort.as_deref(), Some("turbo"));
    settings.clis[0].model = Some("fixture-fast".into());
    settings.clis[0].reasoning_effort = Some("low".into());
    harness.client.save_settings(&settings).await.unwrap();
    assert_eq!(harness.client.start(&request).await.unwrap().id, queued.id);
    harness.client.cancel(&blocker.id).await.unwrap();
    harness.finished(&blocker.id).await;
    let first = harness.finished(&queued.id).await;
    assert_eq!(first.state, TaskState::Succeeded);
    let arguments: Vec<String> = serde_json::from_slice(
        &std::fs::read(harness.workspace.join("fixture-args.json")).unwrap(),
    )
    .unwrap();
    assert!(
        arguments
            .windows(2)
            .any(|pair| pair == ["--model", "fixture-deep"])
    );
    assert!(
        arguments
            .iter()
            .any(|arg| arg == "model_reasoning_effort=\"turbo\"")
    );
    let mut followup = harness.continuation(&first.id, "recall");
    followup.model = Some("fixture-deep".into());
    followup.reasoning_effort = Some("high".into());
    followup.idempotency_key = Some("explicit-overrides".into());
    let second = harness.client.resume(&followup).await.unwrap();
    let second = harness.finished(&second.id).await;
    assert_eq!(second.output, "overrides");
    assert_eq!(second.model.as_deref(), Some("fixture-deep"));
    assert_eq!(second.reasoning_effort.as_deref(), Some("high"));
    followup.model = Some("fixture-fast".into());
    assert_eq!(
        harness.client.resume(&followup).await.unwrap_err().code,
        "idempotency_conflict"
    );
    let third = harness
        .client
        .resume(&harness.continuation(&second.id, "recall"))
        .await
        .unwrap();
    let third = harness.finished(&third.id).await;
    assert_eq!(third.model.as_deref(), Some("fixture-fast"));
    assert_eq!(third.reasoning_effort.as_deref(), Some("low"));
    request.idempotency_key = None;
    request.model = Some("fixture-fast".into());
    request.reasoning_effort = Some("turbo".into());
    let count = harness.client.tasks().await.unwrap().len();
    assert_eq!(
        harness.client.start(&request).await.unwrap_err().code,
        "unsupported_reasoning_effort"
    );
    assert_eq!(harness.client.tasks().await.unwrap().len(), count);
    harness.close().await;
}

#[tokio::test]
async fn model_catalogs_drive_overrides_and_reject_unsupported_dispatches() {
    let harness = Harness::new().await;
    assert_deepseek_model_catalog_and_dispatch(&harness).await;
    for id in CliId::ALL
        .into_iter()
        .filter(|id| !matches!(id, CliId::Zcode | CliId::Deepseek))
    {
        let catalog = harness
            .client
            .cli_models(&CliModelsRequest {
                cli_id: id,
                refresh: false,
                model: None,
            })
            .await
            .unwrap();
        let mut request = harness.request("ready");
        request.cli_id = Some(id);
        request.reasoning_effort = Some("high".into());
        if catalog.reasoning_override {
            let task = harness.client.start(&request).await.unwrap();
            assert_eq!(harness.finished(&task.id).await.state, TaskState::Succeeded);
            let arguments: Vec<String> = serde_json::from_slice(
                &std::fs::read(harness.workspace.join("fixture-args.json")).unwrap(),
            )
            .unwrap();
            let flag = match id {
                CliId::Codex => "model_reasoning_effort=\"high\"",
                CliId::Antigravity | CliId::Claude => "--effort",
                CliId::Hermes => "--reasoning",
                _ => unreachable!(),
            };
            assert!(arguments.iter().any(|value| value == flag));
        } else {
            let count = harness.client.tasks().await.unwrap().len();
            assert_eq!(
                harness.client.start(&request).await.unwrap_err().code,
                "unsupported_capability"
            );
            assert_eq!(harness.client.tasks().await.unwrap().len(), count);
            request.reasoning_effort = None;
            request.model = Some("other".into());
            assert_eq!(
                harness.client.start(&request).await.unwrap_err().code,
                "unsupported_model_override"
            );
            request.model = None;
            let task = harness.client.start(&request).await.unwrap();
            harness.finished(&task.id).await;
            let mut resume = harness.continuation(&task.id, "recall");
            resume.reasoning_effort = Some("high".into());
            assert_eq!(
                harness.client.resume(&resume).await.unwrap_err().code,
                "unsupported_capability"
            );
        }
    }
    harness.close().await;
}

async fn traced_deepseek(harness: &Harness) -> PathBuf {
    let executable = harness.dir.path().join("fixture-dsh");
    std::fs::copy(env!("CARGO_BIN_EXE_pivor-test-agent"), &executable).unwrap();
    std::fs::write(executable.with_extension("acp.jsonl"), "").unwrap();
    let mut settings = harness.client.settings().await.unwrap();
    settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Deepseek)
        .unwrap()
        .executable = executable.to_str().unwrap().into();
    harness.client.save_settings(&settings).await.unwrap();
    executable
}

fn acp_trace(executable: &std::path::Path) -> Vec<Value> {
    std::fs::read_to_string(executable.with_extension("acp.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

async fn assert_deepseek_model_catalog_and_dispatch(harness: &Harness) {
    let executable = traced_deepseek(harness).await;
    let mut query = CliModelsRequest {
        cli_id: CliId::Deepseek,
        refresh: false,
        model: None,
    };
    let catalog = harness.client.cli_models(&query).await.unwrap();
    let official = "deepseek-official/deepseek-flash";
    let account = "deepseek-account/deepseek-flash";
    let custom = "custom/deepseek-flash";
    let slash = "custom/vendor/model-v1";
    assert!(catalog.model_list_supported && catalog.model_override && catalog.reasoning_override);
    assert_eq!(catalog.default_model.as_deref(), Some(official));
    assert_eq!(catalog.reasoning_efforts, ["low", "max"]);
    assert_eq!(
        catalog
            .models
            .iter()
            .map(|model| model.id.as_str())
            .collect::<Vec<_>>(),
        [official, account, custom, slash]
    );
    assert_eq!(catalog.models[0].reasoning_efforts_known, Some(true));
    assert_eq!(
        catalog.models[0].default_reasoning_effort.as_deref(),
        Some("max")
    );
    for model in &catalog.models[1..] {
        assert_eq!(model.reasoning_efforts_known, Some(false));
        assert!(model.reasoning_efforts.is_empty());
    }

    for (index, levels, default) in [
        (1, &["high", "max"][..], Some("high")),
        (2, &["medium"][..], None),
    ] {
        query.model = Some(catalog.models[index].id.clone());
        let queried = harness.client.cli_models(&query).await.unwrap();
        assert_eq!(queried.default_model.as_deref(), Some(official));
        assert_eq!(queried.models[index].reasoning_efforts, levels);
        assert_eq!(
            queried.models[index].default_reasoning_effort.as_deref(),
            default
        );
        assert_eq!(queried.models[index].reasoning_efforts_known, Some(true));
    }
    let mcp = harness.mcp().await;
    let response = mcp
        .call_tool(
            CallToolRequestParams::new("cli_models").with_arguments(
                json!({"cli_id":"deepseek","model":slash})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap();
    assert_ne!(response.is_error, Some(true), "{response:?}");
    let catalog: CliModelCatalog =
        serde_json::from_value(response.structured_content.unwrap()).unwrap();
    assert_eq!(catalog.default_model.as_deref(), Some(official));
    let slash_model = catalog
        .models
        .iter()
        .find(|model| model.id == slash)
        .unwrap();
    assert_eq!(slash_model.reasoning_efforts_known, Some(true));
    assert_eq!(slash_model.default_reasoning_effort, None);
    assert!(slash_model.reasoning_efforts.is_empty());
    mcp.cancel().await.unwrap();

    let trace = acp_trace(&executable);
    assert_eq!(
        trace
            .iter()
            .map(|request| request["method"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["initialize", "session/new", "session/close"]
            .into_iter()
            .chain(
                [
                    "initialize",
                    "session/new",
                    "session/set_config_option",
                    "session/close"
                ]
                .repeat(3)
            )
            .collect::<Vec<_>>()
    );
    let harness_root = harness.dir.path().canonicalize().unwrap();
    let mut isolated = std::collections::HashSet::new();
    for request in trace
        .iter()
        .filter(|request| request["method"] == "session/new")
    {
        let cwd = std::path::Path::new(request["params"]["cwd"].as_str().unwrap());
        assert!(isolated.insert(cwd));
        assert!(!cwd.starts_with(&harness_root));
        assert!(!cwd.exists());
    }
    let selectors: Vec<[String; 2]> = trace
        .iter()
        .filter(|request| request["method"] == "session/set_config_option")
        .map(|request| serde_json::from_str(request["params"]["value"].as_str().unwrap()).unwrap())
        .collect();
    assert_eq!(
        selectors,
        [
            ["deepseek-account", "deepseek-flash"],
            ["custom", "deepseek-flash"],
            ["custom", "vendor/model-v1"],
        ]
    );
    assert!(harness.client.tasks().await.unwrap().is_empty());
    assert!(
        std::fs::read_dir(&harness.workspace)
            .unwrap()
            .next()
            .is_none()
    );

    let mut request = harness.request("ready");
    request.cli_id = Some(CliId::Deepseek);
    for (model, effort, code) in [
        ("deepseek-flash", "high", "invalid_request"),
        ("custom/missing", "medium", "unsupported_model_override"),
        (custom, "high", "unsupported_reasoning_effort"),
        (slash, "medium", "unsupported_reasoning_effort"),
    ] {
        request.model = Some(model.into());
        request.reasoning_effort = Some(effort.into());
        assert_eq!(harness.client.start(&request).await.unwrap_err().code, code);
    }
    assert!(harness.client.tasks().await.unwrap().is_empty());
    for (provider, model, effort) in [
        ("deepseek-account", "deepseek-flash", Some("high")),
        ("custom", "deepseek-flash", Some("medium")),
        ("custom", "deepseek-flash", None),
        ("custom", "vendor/model-v1", None),
    ] {
        request.model = Some(format!("{provider}/{model}"));
        request.reasoning_effort = effort.map(str::to_owned);
        let task = harness.client.start(&request).await.unwrap();
        let task = harness.finished(&task.id).await;
        assert_eq!(task.state, TaskState::Succeeded, "{task:?}");
        assert_eq!(task.model, request.model);
        assert_eq!(task.reasoning_effort, request.reasoning_effort);
        assert_eq!(task.resolved_model, request.model);
        assert_eq!(task.resolved_reasoning_effort, request.reasoning_effort);
        assert_deepseek_patch(&harness.workspace, provider, model, effort);
    }
    assert_eq!(acp_trace(&executable), trace);
}

#[tokio::test]
async fn deepseek_acp_failure_allows_native_tasks_and_rejects_explicit_overrides() {
    let harness = Harness::new().await;
    let executable = traced_deepseek(&harness).await;
    std::fs::write(executable.with_extension("fail-acp"), "").unwrap();
    let error = harness
        .client
        .cli_models(&CliModelsRequest {
            cli_id: CliId::Deepseek,
            refresh: false,
            model: None,
        })
        .await
        .unwrap_err();
    assert_eq!(error.code, "model_query_failed", "{error:?}");
    let failed_query = acp_trace(&executable);
    assert_eq!(failed_query.len(), 2);
    assert_eq!(failed_query[1]["method"], "session/new");

    let mut request = harness.request("remember:native session");
    request.cli_id = Some(CliId::Deepseek);
    let first = harness.client.start(&request).await.unwrap();
    let first = harness.finished(&first.id).await;
    assert_eq!(first.state, TaskState::Succeeded, "{first:?}");
    assert_deepseek_patch(
        &harness.workspace,
        "deepseek-official",
        "deepseek-flash",
        Some("max"),
    );
    let mut resume = harness.continuation(&first.id, "recall");
    let next = harness.client.resume(&resume).await.unwrap();
    let next = harness.finished(&next.id).await;
    assert_eq!(next.state, TaskState::Succeeded, "{next:?}");
    assert_eq!(next.output, "native session");
    assert_eq!(next.provider_session_id, first.provider_session_id);
    assert_eq!(acp_trace(&executable), failed_query);

    let count = harness.client.tasks().await.unwrap().len();
    let arguments = fixture_arguments(&harness.workspace);
    request.model = Some("custom/deepseek-flash".into());
    assert_eq!(
        harness.client.start(&request).await.unwrap_err().code,
        "model_query_failed"
    );
    resume.task_id = next.id;
    resume.reasoning_effort = Some("max".into());
    assert_eq!(
        harness.client.resume(&resume).await.unwrap_err().code,
        "model_query_failed"
    );
    assert_eq!(harness.client.tasks().await.unwrap().len(), count);
    assert_eq!(fixture_arguments(&harness.workspace), arguments);
    harness.close().await;
}

#[tokio::test]
async fn zcode_accepts_fixed_settings_for_new_sessions_and_keeps_native_resume_settings() {
    let harness = Harness::new().await;
    let catalog = harness
        .client
        .cli_models(&CliModelsRequest {
            cli_id: CliId::Zcode,
            refresh: false,
            model: None,
        })
        .await
        .unwrap();
    assert!(catalog.model_list_supported && catalog.model_override && catalog.reasoning_override);
    assert_eq!(
        catalog
            .models
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["GLM-5.4", "GLM-5.3", "GLM-5.3-Flash"]
    );
    assert_eq!(catalog.reasoning_efforts, ["low", "high", "max"]);
    let mut start = harness.request("remember:first turn");
    start.cli_id = Some(CliId::Zcode);
    start.reasoning_effort = Some("medium".into());
    assert_eq!(
        harness.client.start(&start).await.unwrap_err().code,
        "unsupported_reasoning_effort"
    );
    start.reasoning_effort = None;
    let first = harness.client.start(&start).await.unwrap();
    let first = harness.finished(&first.id).await;
    assert_eq!(first.state, TaskState::Succeeded);

    let mut settings = harness.client.settings().await.unwrap();
    let cli = settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Zcode)
        .unwrap();
    cli.model = Some("GLM-5.3".into());
    cli.reasoning_effort = Some("high".into());
    harness.client.save_settings(&settings).await.unwrap();

    let mut resume = harness.continuation(&first.id, "recall");
    resume.model = Some("GLM-5.3".into());
    assert_eq!(
        harness.client.resume(&resume).await.unwrap_err().code,
        "unsupported_capability"
    );
    resume.model = None;
    let second = harness.client.resume(&resume).await.unwrap();
    let second = harness.finished(&second.id).await;
    assert_eq!(second.state, TaskState::Succeeded);
    assert_eq!(second.output, "first turn");
    assert_eq!(second.model, None);
    assert_eq!(second.reasoning_effort, None);
    harness.close().await;
}
