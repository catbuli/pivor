use super::*;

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
    for id in CliId::ALL.into_iter().filter(|id| *id != CliId::Zcode) {
        let catalog = harness
            .client
            .cli_models(&CliModelsRequest {
                cli_id: id,
                refresh: false,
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

#[tokio::test]
async fn zcode_accepts_fixed_settings_for_new_sessions_and_keeps_native_resume_settings() {
    let harness = Harness::new().await;
    let catalog = harness
        .client
        .cli_models(&CliModelsRequest {
            cli_id: CliId::Zcode,
            refresh: false,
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
