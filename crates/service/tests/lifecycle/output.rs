use super::*;

#[tokio::test]
async fn summary_and_standard_tasks_have_distinct_output_rules() {
    let harness = Harness::new().await;
    context_summary::configure(&harness, CliId::Codex, 2).await;
    let mut request = harness.request("schema-final");
    request.output_schema = Some(json!({
        "type":"object","required":["answer"],"properties":{"answer":{"type":"string"}}
    }));
    let standard = harness.client.start(&request).await.unwrap();
    let standard = harness.finished(&standard.id).await;
    assert_eq!(standard.state, TaskState::Succeeded);
    assert_eq!(standard.validation, Some(OutputValidation::Valid));
    assert_eq!(standard.output, "Checking\n{\"answer\":\"complete\"}");
    assert!(standard.answer_span.is_some());
    assert!(standard.provider_session_id.is_some());
    assert!(!standard.events.is_empty());
    let logs = harness.dir.path().join("data/logs");
    assert_eq!(
        std::fs::read_to_string(logs.join(format!("{}.output.txt", standard.id))).unwrap(),
        standard.output
    );

    let source = handoff::start(&harness, "summary-source:success").await;
    let request = context_summary::request(&source, CliId::Codex);
    let target = handoff::handoff(&harness, &request).await;
    let summary = harness.finished(context_summary::summary_id(&target)).await;
    assert_eq!(summary.kind, TaskKind::ContextSummary);
    assert_eq!(summary.state, TaskState::Succeeded);
    assert_eq!(summary.validation, Some(OutputValidation::Valid));
    assert_eq!(
        serde_json::from_str::<Value>(&summary.output).unwrap()["objective"],
        "native schema"
    );
    assert!(summary.provider_session_id.is_none());
    assert!(summary.answer_span.is_none());
    assert!(summary.events.is_empty());
    assert!(!logs.join(format!("{}.output.txt", summary.id)).exists());
    assert!(!logs.join(format!("{}.jsonl", summary.id)).exists());
    harness.close().await;
}

#[tokio::test]
async fn unpersisted_terminal_task_recovers_as_interrupted_without_replay() {
    let harness = Harness::new().await;
    let data = harness.dir.path().join("data");
    let database = data.join("pivor.sqlite3");
    let mut settings = harness.client.settings().await.unwrap();
    settings.max_concurrent_tasks = 1;
    harness.client.save_settings(&settings).await.unwrap();
    let stable = handoff::start(&harness, "already completed").await;
    assert_eq!(stable.state, TaskState::Succeeded);
    let read_persisted = |id: &str| -> Value {
        let connection = rusqlite::Connection::open(&database).unwrap();
        let record: String = connection
            .query_row("SELECT data FROM tasks WHERE id=?1", [id], |row| row.get(0))
            .unwrap();
        serde_json::from_str(&record).unwrap()
    };
    let stable_data = read_persisted(&stable.id);
    let stable_done = harness.completion(&stable.id).await;

    let (connected, ready) = tokio::sync::oneshot::channel();
    let (updates, mut events) = tokio::sync::mpsc::unbounded_channel();
    let client = harness.client.clone();
    let listener = tokio::spawn(async move {
        client
            .watch_task_events(
                || connected.send(()).unwrap(),
                |event| updates.send(event).unwrap(),
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), ready)
        .await
        .unwrap()
        .unwrap();
    let connection = rusqlite::Connection::open(&database).unwrap();
    connection.busy_timeout(Duration::from_secs(5)).unwrap();
    connection
        .execute_batch(
            "CREATE TRIGGER reject_settlement BEFORE UPDATE ON tasks
         WHEN json_extract(NEW.data, '$.prompt')='settlement-gate'
         AND json_extract(NEW.data, '$.state') IN ('succeeded','failed','cancelled','interrupted')
         BEGIN SELECT RAISE(ABORT, 'fixture settlement rejected'); END",
        )
        .unwrap();
    let mut request = harness.request("settlement-gate");
    request.idempotency_key = Some("settlement-recovery".into());
    let task = harness.client.start(&request).await.unwrap();
    wait_until_running(&harness.client, &task.id).await;
    let queued = harness
        .client
        .start(&harness.request("next slot"))
        .await
        .unwrap();
    assert_eq!(
        harness.client.task(&queued.id).await.unwrap().state,
        TaskState::Queued
    );
    std::fs::write(
        harness
            .workspace
            .join(format!("fixture-release-{}", task.id)),
        "",
    )
    .unwrap();
    let terminal = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let event = events.recv().await.unwrap();
            if event.task_id == task.id && event.state.is_terminal() {
                break event;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(terminal.state, TaskState::Succeeded);
    assert_eq!(terminal.session_id, task.session_id);
    assert_eq!(terminal.kind, TaskKind::Standard);
    let snapshot = harness.client.task(&task.id).await.unwrap();
    assert_eq!(snapshot.state, TaskState::Succeeded);
    assert_eq!(snapshot.output, "fixture ready");
    assert!(snapshot.provider_session_id.is_some());
    let done = harness.completion(&task.id).await;
    assert_eq!(done["state"], "succeeded");
    assert_eq!(done["output"], snapshot.output);
    assert_eq!(
        done["provider_session_id"],
        json!(snapshot.provider_session_id)
    );
    assert_eq!(read_persisted(&task.id)["state"], "running");
    assert_eq!(
        harness.finished(&queued.id).await.state,
        TaskState::Succeeded
    );
    let queued_data = read_persisted(&queued.id);
    let queued_done = harness.completion(&queued.id).await;
    let executions = harness.workspace.join("settlement-executions");
    let expected_executions = format!("{}\n", task.id);
    assert_eq!(
        std::fs::read_to_string(&executions).unwrap(),
        expected_executions
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        while harness.client.health().await.unwrap().active_tasks != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    harness.client.shutdown().await.unwrap();
    harness.server.await.unwrap().unwrap();
    listener.await.unwrap().unwrap();
    while let Ok(event) = events.try_recv() {
        assert!(
            event.task_id != task.id || !event.state.is_terminal(),
            "{event:?}"
        );
    }

    connection
        .execute_batch("DROP TRIGGER reject_settlement")
        .unwrap();
    drop(connection);
    let server = tokio::spawn(pivor_service::serve(data.clone()));
    let client = connect(&data).await;
    let recovered = client.task(&task.id).await.unwrap();
    assert_eq!(recovered.id, task.id);
    assert_eq!(recovered.session_id, task.session_id);
    assert_eq!(recovered.state, TaskState::Interrupted);
    let error = recovered.error.unwrap();
    assert!(
        error.contains("background service exited unexpectedly"),
        "{error}"
    );
    assert!(error.contains("The task was not replayed"), "{error}");
    assert_eq!(
        recovered.failure.unwrap().category,
        TaskFailureCategory::Interrupted
    );
    assert_eq!(read_persisted(&task.id)["state"], "interrupted");
    assert_eq!(read_persisted(&stable.id), stable_data);
    assert_eq!(read_persisted(&queued.id), queued_data);
    let read_done = |id: &str| -> Value {
        serde_json::from_slice(&std::fs::read(harness.ipc.0.join(format!("{id}.done"))).unwrap())
            .unwrap()
    };
    assert_eq!(read_done(&stable.id), stable_done);
    assert_eq!(read_done(&queued.id), queued_done);
    let done = read_done(&task.id);
    assert_eq!(done["state"], "interrupted");
    assert_eq!(done["error"], error);
    let replay = client.start(&request).await.unwrap();
    assert_eq!(
        (replay.id, replay.state, replay.dispatch_created),
        (task.id, TaskState::Interrupted, Some(false))
    );
    assert_eq!(client.health().await.unwrap().active_tasks, 0);
    assert_eq!(
        std::fs::read_to_string(executions).unwrap(),
        expected_executions
    );
    client.shutdown().await.unwrap();
    server.await.unwrap().unwrap();
}

#[tokio::test]
async fn zcode_retains_tools_and_observed_settings_while_streaming_answer_text() {
    let harness = Harness::new().await;
    let client = harness.client.clone();
    let (connected, ready) = tokio::sync::oneshot::channel();
    let (updates, mut events) = tokio::sync::mpsc::unbounded_channel();
    let listener = tokio::spawn(async move {
        client
            .watch_task_events(
                || connected.send(()).unwrap(),
                |event| updates.send(event).unwrap(),
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), ready)
        .await
        .unwrap()
        .unwrap();
    let mut request = harness.request("zcode-streaming");
    request.cli_id = Some(CliId::Zcode);
    let started = harness.client.start(&request).await.unwrap();
    let streaming = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(event) = events.recv().await {
            if event.task_id == started.id && event.state == TaskState::Running {
                let task = harness.client.task(&started.id).await.unwrap();
                if task.output == "ZCODE" {
                    return task;
                }
            }
        }
        panic!("task stream closed before reporting the partial response");
    })
    .await
    .unwrap();
    assert_eq!(streaming.state, TaskState::Running);
    assert!(streaming.last_activity_at.is_some());
    assert_eq!(streaming.resolved_model.as_deref(), Some("GLM-5.4"));
    assert_eq!(streaming.resolved_reasoning_effort.as_deref(), Some("max"));
    std::fs::write(harness.workspace.join("fixture-finish-zcode-streaming"), []).unwrap();

    let finished = harness.finished(&started.id).await;
    assert_eq!(finished.state, TaskState::Succeeded);
    assert_eq!(finished.output, "ZCODE_OK");
    assert_eq!(finished.resolved_model, streaming.resolved_model);
    assert_eq!(
        finished.resolved_reasoning_effort,
        streaming.resolved_reasoning_effort
    );
    assert_eq!(finished.events.len(), 8);
    for (index, event) in finished.events.iter().enumerate() {
        assert_eq!(event.sequence, index as u32 + 1);
        assert_ne!(event.kind, "model.streaming");
    }
    let (diagnostics, progress): (Vec<_>, Vec<_>) = finished
        .events
        .iter()
        .partition(|event| event.kind == "stderr");
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].text, "Warning: ZCode standalone diagnostic");
    assert_eq!(progress[1].steps[0].title, "Call tool: Read");
    let failure = &progress[2].steps[0];
    assert_eq!(failure.title, "Model request failed");
    assert_eq!(failure.state, ExecutionStepState::Failed);
    assert_eq!(
        failure.detail.as_deref(),
        Some("Request frequency limit reached")
    );
    assert_eq!(progress[3].steps[0].title, "Retrying model request");
    assert_eq!(progress[4].steps[0].state, ExecutionStepState::Completed);
    let log = std::fs::read_to_string(
        harness
            .dir
            .path()
            .join("data/logs")
            .join(format!("{}.jsonl", started.id)),
    )
    .unwrap();
    assert_eq!(log.matches("reasoning_delta").count(), 250);
    assert_eq!(log.matches("ZCode provider diagnostic line").count(), 250);
    assert!(!finished.output_truncated);
    harness.close().await;
    listener.await.unwrap().unwrap();
}

#[tokio::test]
async fn zcode_stderr_only_startup_failure_reports_the_process_diagnostic() {
    let harness = Harness::new().await;
    let mut request = harness.request("zcode-stderr-only");
    request.cli_id = Some(CliId::Zcode);
    let started = harness.client.start(&request).await.unwrap();
    let failed = harness.finished(&started.id).await;
    assert_eq!(failed.state, TaskState::Failed);
    assert_eq!(failed.exit_code, Some(7));
    assert_eq!(failed.events.len(), 1);
    assert_eq!(failed.events[0].kind, "stderr");
    assert_eq!(failed.events[0].text, "ZCode initialization failed");
    assert!(
        failed
            .error
            .as_deref()
            .is_some_and(|message| message.contains("ZCode initialization failed"))
    );
    harness.close().await;
}

#[tokio::test]
async fn observed_settings_are_published_live_and_survive_service_restart() {
    let harness = Harness::new().await;
    let client = harness.client.clone();
    let (connected, ready) = tokio::sync::oneshot::channel();
    let (updates, mut events) = tokio::sync::mpsc::unbounded_channel();
    let listener = tokio::spawn(async move {
        client
            .watch_task_events(
                || {
                    connected.send(()).unwrap();
                },
                |event| {
                    updates.send(event).unwrap();
                },
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), ready)
        .await
        .unwrap()
        .unwrap();
    let mut request = harness.request("observed-settings");
    request.model = Some("fixture-fast".into());
    request.reasoning_effort = Some("low".into());
    let task = harness.client.start(&request).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(event) = events.recv().await {
            if event.task_id == task.id
                && event.state == TaskState::Running
                && event.sequence.is_some()
            {
                let snapshot = harness.client.task(&task.id).await.unwrap();
                if snapshot.resolved_model.as_deref() == Some("fixture-initial") {
                    assert_eq!(
                        snapshot.resolved_reasoning_effort.as_deref(),
                        Some("medium")
                    );
                    assert_eq!(snapshot.model.as_deref(), Some("fixture-fast"));
                    assert_eq!(snapshot.reasoning_effort.as_deref(), Some("low"));
                    return;
                }
            }
        }
        panic!("task stream closed before reporting live settings");
    })
    .await
    .unwrap();
    std::fs::write(
        harness.workspace.join("fixture-finish-observed-settings"),
        [],
    )
    .unwrap();
    let finished = harness.finished(&task.id).await;
    assert_eq!(finished.state, TaskState::Succeeded);
    assert_eq!(finished.resolved_model.as_deref(), Some("fixture-final"));
    assert_eq!(finished.resolved_reasoning_effort.as_deref(), Some("high"));
    let mcp = harness.mcp().await;
    for mode in ["full", "compact"] {
        let response = mcp
            .call_tool(
                CallToolRequestParams::new("task_result").with_arguments(
                    json!({"task_id":task.id,"response_mode":mode})
                        .as_object()
                        .unwrap()
                        .clone(),
                ),
            )
            .await
            .unwrap()
            .structured_content
            .unwrap();
        assert_eq!(response["resolved_model"], "fixture-final");
        assert_eq!(response["resolved_reasoning_effort"], "high");
        if mode == "full" {
            assert_eq!(response["model"], "fixture-fast");
            assert_eq!(response["reasoning_effort"], "low");
        }
    }
    mcp.cancel().await.unwrap();

    let Harness {
        dir,
        ipc,
        client,
        server,
        ..
    } = harness;
    client.shutdown().await.unwrap();
    server.await.unwrap().unwrap();
    listener.await.unwrap().unwrap();
    let data = dir.path().join("data");
    let server = tokio::spawn(pivor_service::serve(data.clone()));
    let client = connect(&data).await;
    let saved = client.task(&task.id).await.unwrap();
    assert_eq!(saved.resolved_model, finished.resolved_model);
    assert_eq!(
        saved.resolved_reasoning_effort,
        finished.resolved_reasoning_effort
    );
    assert_eq!(saved.model.as_deref(), Some("fixture-fast"));
    assert_eq!(saved.reasoning_effort.as_deref(), Some("low"));
    client.shutdown().await.unwrap();
    server.await.unwrap().unwrap();
    drop(ipc);
}

#[tokio::test]
async fn task_stream_requires_auth_and_delivers_states_and_output_events() {
    let harness = Harness::new().await;
    let discovery: Discovery = serde_json::from_slice(
        &std::fs::read(harness.dir.path().join("data/runtime.json")).unwrap(),
    )
    .unwrap();
    let response = reqwest::get(format!("{}/api/v1/tasks/stream", discovery.endpoint))
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::UNAUTHORIZED);

    let client = harness.client.clone();
    let (connected, ready) = tokio::sync::oneshot::channel();
    let (updates, mut events) = tokio::sync::mpsc::unbounded_channel();
    let listener = tokio::spawn(async move {
        client
            .watch_task_events(
                || {
                    connected.send(()).unwrap();
                },
                |event| {
                    updates.send(event).unwrap();
                },
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), ready)
        .await
        .unwrap()
        .unwrap();

    let task = harness
        .client
        .start(&harness.request("progress"))
        .await
        .unwrap();
    let events = tokio::time::timeout(Duration::from_secs(10), async {
        let mut states = Vec::new();
        let mut sequence = 0;
        loop {
            let event = events.recv().await.unwrap();
            assert_eq!(event.task_id, task.id);
            assert_eq!(event.session_id, task.session_id);
            assert!(!event.updated_at.is_empty());
            if let Some(next) = event.sequence {
                assert!(next > sequence);
                sequence = next;
            } else {
                states.push(event.state);
            }
            if event.state.is_terminal() {
                return (states, sequence);
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(
        events.0,
        [
            TaskState::Queued,
            TaskState::Starting,
            TaskState::Running,
            TaskState::Succeeded
        ]
    );
    assert!(events.1 > 0);
    assert_eq!(
        harness.client.task(&task.id).await.unwrap().state,
        TaskState::Succeeded
    );
    tokio::time::timeout(Duration::from_secs(5), harness.close())
        .await
        .unwrap();
    listener.await.unwrap().unwrap();
}

#[tokio::test]
async fn service_logs_exclude_task_prompt_output_and_events() {
    let harness = Harness::new().await;
    let secret = "service-log-private-fixture-content";
    let prompt = format!("remember:{secret}");
    let task = harness
        .client
        .start(&harness.request(&prompt))
        .await
        .unwrap();
    let completed = harness.finished(&task.id).await;
    assert_eq!(completed.prompt, prompt);
    assert_eq!(completed.state, TaskState::Succeeded);
    let continued = harness
        .client
        .resume(&harness.continuation(&task.id, "recall"))
        .await
        .unwrap();
    let completed = harness.finished(&continued.id).await;
    assert_eq!(completed.output, secret);
    let data = harness.dir.path().join("data");
    let raw_output =
        std::fs::read_to_string(data.join("logs").join(format!("{}.jsonl", continued.id))).unwrap();
    assert!(raw_output.contains(secret));
    let log = std::fs::read_to_string(pivor_client::app_log::path(&data)).unwrap();
    assert!(log.contains("[service/settings] Service settings saved"));
    assert!(!log.contains(secret));
    assert!(!log.contains("fixture ready"));
    assert!(!log.contains("item.completed"));
    harness.close().await;
}

#[tokio::test]
async fn protocol_failures_preserve_provider_errors_when_the_cli_exits_nonzero() {
    let harness = Harness::new().await;
    let mut failures = Vec::new();
    for (prompt, expected, category, status) in [
        (
            "provider-rate-limit",
            "429 Too Many Requests",
            TaskFailureCategory::RateLimit,
            429,
        ),
        (
            "provider-unavailable",
            "503 Service Unavailable",
            TaskFailureCategory::ServiceUnavailable,
            503,
        ),
    ] {
        let task = harness
            .client
            .start(&harness.request(prompt))
            .await
            .unwrap();
        let result = harness.finished(&task.id).await;
        assert_eq!(result.state, TaskState::Failed);
        assert_eq!(result.exit_code, Some(1));
        let failure = result.failure.as_ref().unwrap();
        assert_eq!(failure.category, category);
        assert_eq!(failure.http_status, Some(status));
        assert_eq!(failure.source, TaskFailureSource::Cli);
        assert!(failure.message.contains(expected));
        let error = result.error.as_deref().unwrap();
        assert!(error.contains(expected), "{error}");
        assert!(error.contains("exit code 1"), "{error}");
        assert!(error.contains("Executable:"), "{error}");
        assert!(
            error.contains("Reading additional input from stdin"),
            "{error}"
        );
        assert_eq!(
            harness.client.task(&task.id).await.unwrap().error,
            result.error
        );
        failures.push((
            task.id,
            result.error,
            serde_json::to_value(result.failure).unwrap(),
        ));
    }
    harness.client.shutdown().await.unwrap();
    harness.server.await.unwrap().unwrap();
    let data = harness.dir.path().join("data");
    let server = tokio::spawn(pivor_service::serve(data.clone()));
    let client = connect(&data).await;
    let harness = Harness {
        client,
        server,
        ..harness
    };
    for (id, error, failure) in failures {
        let task = harness.client.task(&id).await.unwrap();
        assert_eq!(task.state, TaskState::Failed);
        assert_eq!(task.error, error);
        assert_eq!(serde_json::to_value(task.failure).unwrap(), failure);
    }
    harness.close().await;
}

#[tokio::test]
async fn cli_warnings_do_not_fail_tasks_but_damaged_output_cannot_report_success() {
    let harness = Harness::new().await;
    for id in CliId::ALL {
        for prompt in ["runtime-warning", "oversized-protocol", "invalid-utf8"] {
            let mut request = harness.request(prompt);
            request.cli_id = Some(id);
            let task = harness.client.start(&request).await.unwrap();
            let result = harness.finished(&task.id).await;
            if prompt == "runtime-warning" {
                assert_eq!(result.state, TaskState::Succeeded, "{id:?}: {result:?}");
                assert!(result.error.is_none());
                assert!(result.failure.is_none());
                assert!(result.events.iter().any(|event| event.kind == "stderr"
                    && event.text.contains("fixture runtime diagnostic")));
            } else {
                assert_eq!(
                    result.state,
                    if id == CliId::Hermes {
                        TaskState::Interrupted
                    } else {
                        TaskState::Failed
                    },
                    "{id:?}: {result:?}"
                );
                let failure = result.failure.unwrap();
                assert_eq!(failure.category, TaskFailureCategory::Protocol);
                assert_eq!(failure.source, TaskFailureSource::Service);
                assert!(
                    result
                        .error
                        .unwrap()
                        .contains(if prompt == "oversized-protocol" {
                            "stdout line exceeds"
                        } else {
                            "invalid UTF-8"
                        })
                );
            }
        }
    }
    harness.close().await;
}

#[tokio::test]
async fn timeout_invalid_protocol_and_nonzero_are_not_success() {
    let harness = Harness::new().await;
    for prompt in ["sleep", "missing-end", "nonzero"] {
        let mut request = harness.request(prompt);
        request.timeout_secs = Some(1);
        let task = harness.client.start(&request).await.unwrap();
        let result = harness.finished(&task.id).await;
        assert_eq!(result.state, TaskState::Failed);
        assert!(result.error.is_some());
        if prompt == "nonzero" {
            assert_eq!(result.exit_code, Some(7));
        }
    }
    for id in [CliId::Antigravity, CliId::Zcode, CliId::Deepseek] {
        let mut request = harness.request("reported-failure");
        request.cli_id = Some(id);
        let task = harness.client.start(&request).await.unwrap();
        assert_eq!(harness.finished(&task.id).await.state, TaskState::Failed);
    }
    harness.close().await;
}

#[tokio::test]
async fn output_is_bounded_and_disconnect_does_not_cancel() {
    let harness = Harness::new().await;
    let temporary_client = ServiceClient::discover(&harness.dir.path().join("data"))
        .await
        .unwrap();
    let task = temporary_client
        .start(&harness.request("large"))
        .await
        .unwrap();
    drop(temporary_client);
    let result = harness.finished(&task.id).await;
    assert_eq!(result.state, TaskState::Succeeded, "{result:?}");
    assert!(result.output_truncated);
    assert!(result.output.len() <= MAX_OUTPUT_BYTES);
    assert_eq!(result.output_total_bytes, Some(MAX_LOG_BYTES as u64));
    assert_eq!(result.output_source_truncated, Some(true));
    assert!(result.events.len() >= 80);
    assert!(result.events.len() <= MAX_EVENTS);
    assert!(result.events[0].sequence > 1);
    assert!(result.events.iter().all(|event| event.text.len() <= 512));
    let retained_bytes: usize = result
        .events
        .iter()
        .map(|event| {
            event.text.len()
                + event
                    .steps
                    .iter()
                    .map(|step| {
                        step.title.len()
                            + step.id.as_deref().unwrap_or_default().len()
                            + step.detail.as_deref().unwrap_or_default().len()
                    })
                    .sum::<usize>()
        })
        .sum();
    assert!(retained_bytes <= MAX_OUTPUT_BYTES);
    let log = std::fs::read_to_string(
        harness
            .dir
            .path()
            .join(format!("data/logs/{}.jsonl", task.id)),
    )
    .unwrap();
    assert!(log.len() <= MAX_LOG_BYTES);
    assert!(log.contains(&"x".repeat(1024)));
    harness.close().await;
}

#[tokio::test]
async fn output_schema_validates_the_final_answer_independently_of_the_output_page() {
    let harness = Harness::new().await;
    let schema = json!({
        "$id": "https://example.invalid/root",
        "$defs": {"answer": {"$anchor":"answer","type":"string"}},
        "type":"object",
        "required":["answer"],
        "properties":{"answer":{"$ref":"#answer"}}
    });
    let mut request = harness.request("schema-final");
    request.output_schema = Some(schema.clone());
    let started = harness.client.start(&request).await.unwrap();
    let final_answer = harness.finished(&started.id).await;
    assert_eq!(final_answer.state, TaskState::Succeeded);
    assert_eq!(final_answer.output, "Checking\n{\"answer\":\"complete\"}");
    assert_eq!(final_answer.validation, Some(OutputValidation::Valid));
    assert_eq!(
        final_answer.answer_span,
        Some(AnswerSpan { start: 9, end: 30 })
    );

    let mut resume = harness.continuation(&started.id, "schema-wrong-type");
    resume.output_schema = Some(schema.clone());
    let resumed = harness.client.resume(&resume).await.unwrap();
    let resumed = harness.finished(&resumed.id).await;
    assert_eq!(resumed.state, TaskState::Succeeded);

    let mcp = harness.mcp().await;
    let result = async |id: &str, mode: &str| {
        mcp.call_tool(
            CallToolRequestParams::new("task_result").with_arguments(
                json!({"task_id":id,"response_mode":mode,"limit":1024})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap()
        .structured_content
        .unwrap()
    };
    for mode in ["full", "compact"] {
        let response = result(&resumed.id, mode).await;
        assert_eq!(response["state"], "succeeded");
        assert_eq!(response["output"], r#"{"answer":42}"#);
        assert_eq!(
            response["validation"],
            json!({"status":"invalid","path":"/answer","reason":"type"})
        );
    }

    for (prompt, status) in [
        ("schema-missing", OutputValidation::Missing),
        ("schema-long", OutputValidation::Valid),
        ("schema-truncated", OutputValidation::Truncated),
        ("oversized-protocol", OutputValidation::Truncated),
    ] {
        request.prompt = prompt.into();
        let started = harness.client.start(&request).await.unwrap();
        let task = harness.finished(&started.id).await;
        assert_eq!(task.validation.as_ref(), Some(&status), "{prompt}");
        if prompt == "schema-long" {
            assert!(task.output_next_offset.is_some());
            assert_eq!(task.output_source_truncated, Some(false));
            let span = task.answer_span.unwrap();
            assert_eq!(u64::from(span.end), task.output_total_bytes.unwrap());
            assert!(span.end as usize > task.output.len());
        }
        if prompt == "schema-truncated" {
            assert_eq!(task.output_source_truncated, Some(true));
        }
        if prompt == "oversized-protocol" {
            assert_eq!(task.state, TaskState::Failed);
        } else {
            assert_eq!(task.state, TaskState::Succeeded);
        }
    }

    let plain = harness
        .client
        .start(&harness.request("ready"))
        .await
        .unwrap();
    harness.finished(&plain.id).await;
    for mode in ["full", "compact"] {
        assert!(result(&plain.id, mode).await.get("validation").is_none());
    }
    mcp.cancel().await.unwrap();
    harness.close().await;
}

#[tokio::test]
async fn task_result_pages_and_task_status_filters_retained_events() {
    let harness = Harness::new().await;
    let task = harness
        .client
        .start(&harness.request("long-output"))
        .await
        .unwrap();
    assert_eq!(harness.finished(&task.id).await.state, TaskState::Succeeded);
    let mcp = harness.mcp().await;
    let read_task = async |tool, arguments: serde_json::Value| -> TaskRecord {
        let response = mcp
            .call_tool(
                CallToolRequestParams::new(tool)
                    .with_arguments(arguments.as_object().unwrap().clone()),
            )
            .await
            .unwrap();
        assert_ne!(response.is_error, Some(true));
        serde_json::from_value(response.structured_content.unwrap()).unwrap()
    };
    let expected = format!("A{}■", "€✓".repeat(30_000));
    let total = expected.len() as u64;
    let initial = read_task("task_result", serde_json::json!({"task_id": task.id})).await;
    for (name, args, budget) in [
        ("task_status", json!({"after_sequence":9999}), 2048),
        ("task_wait", json!({}), 2048),
        ("task_result", json!({"limit":1024}), 4096),
        ("task_result", json!({"offset":179980, "limit":100}), 2048),
        ("task_result", json!({}), 18432),
    ] {
        let mut args = args;
        args["task_id"] = json!(task.id);
        args["response_mode"] = "compact".into();
        let response = mcp
            .call_tool(
                CallToolRequestParams::new(name).with_arguments(args.as_object().unwrap().clone()),
            )
            .await
            .unwrap();
        let frame = json!({"jsonrpc":"2.0","id":10,"result":response});
        let content = &frame["result"]["structuredContent"];
        let text: Value =
            serde_json::from_str(frame["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(*content, text);
        assert_eq!(content["id"], task.id);
        assert_eq!(content["permission"], "read_only");
        for key in [
            "events",
            "prompt",
            "files",
            "cwd",
            "provider_session_id",
            "permission_context",
        ] {
            assert!(content.get(key).is_none());
        }
        assert!(
            frame.to_string().len() < budget,
            "{name} exceeded {budget} bytes"
        );
        if name == "task_result" {
            assert_eq!(content["output_incomplete"], false);
            assert_eq!(content["output_total_bytes"], total);
            let output = content["output"].as_str().unwrap();
            let offset = content["output_offset"].as_u64().unwrap() as usize;
            assert_eq!(output, &expected[offset..offset + output.len()]);
            if args.get("limit").is_none() {
                assert!((8189..=8192).contains(&output.len()));
                assert_eq!(content["output_next_offset"], output.len());
            }
        } else {
            assert!(content.get("output").is_none());
        }
    }
    assert_eq!(initial.output.len(), MAX_OUTPUT_BYTES);
    assert!(initial.output_truncated);
    assert_eq!(initial.output_offset, Some(0));
    assert_eq!(initial.output_total_bytes, Some(total));
    assert_eq!(initial.output_next_offset, Some(MAX_OUTPUT_BYTES as u64));

    let mut combined = initial.output.clone();
    let mut next = initial.output_next_offset;
    while let Some(offset) = next {
        let page = read_task(
            "task_result",
            serde_json::json!({"task_id": task.id, "offset": offset, "limit": MAX_OUTPUT_BYTES}),
        )
        .await;
        assert_eq!(page.output_offset, Some(offset));
        assert_eq!(page.output_total_bytes, Some(total));
        assert!(!page.output.is_empty() && page.output.len() <= MAX_OUTPUT_BYTES);
        combined.push_str(&page.output);
        assert_eq!(page.output_truncated, page.output_next_offset.is_some());
        assert_eq!(
            page.output_next_offset,
            (combined.len() < expected.len()).then_some(combined.len() as u64)
        );
        next = page.output_next_offset;
    }
    assert_eq!(combined.as_bytes(), expected.as_bytes());

    let sequence = initial.events[0].sequence;
    let status = read_task(
        "task_status",
        serde_json::json!({"task_id": task.id, "after_sequence": sequence}),
    )
    .await;
    let expected_sequences: Vec<_> = initial.events[1..]
        .iter()
        .map(|event| event.sequence)
        .collect();
    assert!(!expected_sequences.is_empty());
    assert_eq!(
        status
            .events
            .iter()
            .map(|event| event.sequence)
            .collect::<Vec<_>>(),
        expected_sequences
    );

    let shifted = harness
        .client
        .task_view(
            &task.id,
            &TaskQuery {
                after_sequence: initial.events.last().map(|event| event.sequence),
                offset: Some(2),
                limit: Some(1),
            },
        )
        .await
        .unwrap();
    assert!(shifted.events.is_empty());
    assert_eq!(shifted.output, "✓");
    assert_eq!(shifted.output_offset, Some(4));
    assert_eq!(shifted.output_next_offset, Some(7));

    let exhausted = harness
        .client
        .task_view(
            &task.id,
            &TaskQuery {
                offset: Some(u64::MAX),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(exhausted.output.is_empty());
    assert_eq!(exhausted.output_offset, Some(total));
    assert_eq!(exhausted.output_next_offset, None);
    assert!(!exhausted.output_truncated);
    for limit in [0, MAX_OUTPUT_BYTES as u32 + 1] {
        let error = harness
            .client
            .task_view(
                &task.id,
                &TaskQuery {
                    limit: Some(limit),
                    ..Default::default()
                },
            )
            .await
            .unwrap_err();
        assert_eq!(error.code, "invalid_request");
    }

    let output_file = harness
        .dir
        .path()
        .join(format!("data/logs/{}.output.txt", task.id));
    assert_eq!(std::fs::read(&output_file).unwrap(), expected.as_bytes());
    std::fs::remove_file(output_file).unwrap();
    let fallback = harness
        .client
        .task_view(
            &task.id,
            &TaskQuery {
                offset: Some(1),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(fallback.output, initial.output[1..]);
    assert_eq!(fallback.output_storage_shortfall, Some(true));
    assert_eq!(fallback.output_source_truncated, Some(false));
    let compact = mcp
        .call_tool(
            CallToolRequestParams::new("task_result").with_arguments(
                json!({"task_id":task.id,"response_mode":"compact","offset":MAX_OUTPUT_BYTES})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap()
        .structured_content
        .unwrap();
    assert_eq!(compact["output_incomplete"], true);
    assert!(compact.get("output_next_offset").is_none());
    assert_eq!(fallback.output_total_bytes, Some(MAX_OUTPUT_BYTES as u64));
    assert_eq!(fallback.output_next_offset, None);
    mcp.cancel().await.unwrap();
    harness.close().await;
}
