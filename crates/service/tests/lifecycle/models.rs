use super::*;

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
async fn agent_model_defaults_are_frozen_and_task_parameters_take_precedence() {
    let harness = Harness::new().await;
    let catalog = harness
        .client
        .agent_models(&CliModelsRequest {
            cli_id: CliId::Codex,
            refresh: false,
        })
        .await
        .unwrap();
    assert_eq!(catalog.models.len(), 2);
    assert_eq!(catalog.models[1].reasoning_efforts, ["high", "turbo"]);
    assert_eq!(catalog.default_model.as_deref(), Some("fixture-fast"));
    let mut settings = harness.client.settings().await.unwrap();
    settings.agents[0].model = Some("fixture-deep".into());
    settings.agents[0].reasoning_effort = Some("turbo".into());
    settings = harness.client.save_settings(&settings).await.unwrap();
    let blocker = harness
        .client
        .start(&harness.request("sleep"))
        .await
        .unwrap();
    let mut request = harness.request("remember:overrides");
    request.idempotency_key = Some("frozen-defaults".into());
    let queued = harness.client.start(&request).await.unwrap();
    assert_eq!(queued.model.as_deref(), Some("fixture-deep"));
    assert_eq!(queued.reasoning_effort.as_deref(), Some("turbo"));
    settings.agents[0].model = Some("fixture-fast".into());
    settings.agents[0].reasoning_effort = Some("low".into());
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
    for id in CliId::ALL {
        let catalog = harness
            .client
            .agent_models(&CliModelsRequest {
                cli_id: id,
                refresh: false,
            })
            .await
            .unwrap();
        let mut request = harness.request("ready");
        request.cli_id = id;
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
