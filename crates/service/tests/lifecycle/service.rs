use super::*;

#[tokio::test]
async fn stateless_http_records_only_valid_inline_clients_and_limits_polling() {
    let harness = Harness::new().await;
    let discovery: Discovery = serde_json::from_slice(
        &std::fs::read(harness.dir.path().join("data/runtime.json")).unwrap(),
    )
    .unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let version = "2026-07-28";
    let post = async |method: &str, mut meta: Value| {
        let mut request = http
            .post(format!("{}/mcp", discovery.endpoint))
            .bearer_auth(&discovery.mcp_token)
            .header("Accept", "application/json, text/event-stream")
            .header("Mcp-Method", method)
            .header("Mcp-Protocol-Version", version);
        meta["io.modelcontextprotocol/protocolVersion"] = version.into();
        let mut params = json!({"_meta":meta});
        if method == "tools/call" {
            request = request.header("Mcp-Name", "session_list");
            params["name"] = "session_list".into();
            params["arguments"] = json!({});
        }
        request
            .json(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
            .send()
            .await
            .unwrap()
    };
    let meta = |name: &str, version: &str| {
        json!({
            "io.modelcontextprotocol/clientInfo":{"name":name,"version":version},
            "io.modelcontextprotocol/clientCapabilities":{}
        })
    };
    let query = async |method: &str, metadata| {
        let response = post(method, metadata)
            .await
            .error_for_status()
            .unwrap()
            .text()
            .await
            .unwrap();
        let body = response
            .lines()
            .filter_map(|s| s.strip_prefix("data:"))
            .find(|s| s.contains("jsonrpc"))
            .unwrap_or(&response);
        let frame: Value = serde_json::from_str(body).unwrap();
        assert!(frame["result"].is_object(), "{frame}");
        frame["result"].clone()
    };
    let mut invalid = meta("invalid", "1");
    invalid["io.modelcontextprotocol/clientCapabilities"] = json!(false);
    assert!(post("tools/list", invalid).await.status().is_client_error());
    query(
        "tools/list",
        json!({"io.modelcontextprotocol/clientCapabilities":{}}),
    )
    .await;
    query("tools/call", meta(" \n", "1")).await;
    assert!(
        harness
            .client
            .connection_history()
            .await
            .unwrap()
            .is_empty()
    );
    let client = meta("codex", "1");
    let discovered = query("server/discover", client.clone()).await;
    assert!(
        discovered["supportedVersions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == version)
    );
    let history = harness.client.connection_history().await.unwrap();
    assert_eq!(history.len(), 1);
    let record = &history[0];
    assert_eq!(record.event.transport, "http");
    assert!(record.event.client_id.is_none() && record.event.config_key.is_none());
    assert_eq!(record.event.client_name, "codex");
    assert_eq!(record.event.client_version, "1");
    tokio::time::sleep(Duration::from_millis(10)).await;
    let (tools, result) = tokio::join!(
        query("tools/list", client.clone()),
        query("tools/call", client.clone())
    );
    assert_eq!(tools["cacheScope"], "public");
    assert_eq!(result["structuredContent"]["sessions"], json!([]));
    assert_eq!(
        harness.client.connection_history().await.unwrap()[0].connected_at,
        record.connected_at
    );
    for (method, name, version) in [
        ("tools/call", "codex", "2"),
        ("tools/list", "different", "2"),
        ("prompts/list", "another", "3"),
    ] {
        query(method, meta(name, version)).await;
        let history = harness.client.connection_history().await.unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].event.client_name, name);
        assert_eq!(history[0].event.client_version, version);
        assert!(history[0].event.client_id.is_none());
        query("tools/call", client.clone()).await;
        assert_eq!(
            harness.client.connection_history().await.unwrap()[0]
                .event
                .client_name,
            name
        );
    }
    assert!(harness.client.tasks().await.unwrap().is_empty());
    harness.close().await;
}

#[tokio::test]
async fn http_mcp_lists_tools_and_dispatches_into_same_store() {
    let harness = Harness::new().await;
    let mut settings = harness.client.settings().await.unwrap();
    settings.restrict_workspaces = false;
    settings.workspaces.clear();
    harness.client.save_settings(&settings).await.unwrap();
    let service = harness.mcp().await;
    let tools = service.list_tools(Default::default()).await.unwrap();
    assert!(tools_match_contract(&tools.tools));
    for name in ["task_start", "task_resume", "task_handoff"] {
        let tool = tools.tools.iter().find(|tool| tool.name == name).unwrap();
        assert!(tool.input_schema["properties"]["reasoning_effort"].is_object());
        assert!(
            !tool.input_schema["required"]
                .as_array()
                .unwrap()
                .iter()
                .any(|field| field == "reasoning_effort")
        );
    }
    let catalog = service
        .call_tool(
            CallToolRequestParams::new("cli_models").with_arguments(
                serde_json::json!({"cli_id":"codex"})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap();
    assert_ne!(catalog.is_error, Some(true));
    assert_eq!(
        catalog.structured_content.unwrap()["models"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let clis = service
        .call_tool(CallToolRequestParams::new("cli_list"))
        .await
        .unwrap();
    let clis: Vec<CliStatus> =
        serde_json::from_str(&clis.content[0].as_text().unwrap().text).unwrap();
    assert!(
        clis[0]
            .capabilities
            .reasoning_efforts
            .contains(&"high".to_owned())
    );
    let mut request = harness.request("remember:mcp context");
    request.reasoning_effort = Some("high".to_owned());
    let mut invalid = serde_json::to_value(&request).unwrap();
    invalid["reasoning_effort"] = serde_json::json!("invalid");
    let invalid = service
        .call_tool(
            CallToolRequestParams::new("task_start")
                .with_arguments(invalid.as_object().unwrap().clone()),
        )
        .await
        .unwrap();
    assert_eq!(invalid.is_error, Some(true));
    assert!(harness.client.tasks().await.unwrap().is_empty());
    let result = service
        .call_tool(
            CallToolRequestParams::new("task_start").with_arguments(
                serde_json::to_value(request)
                    .unwrap()
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap();
    assert_ne!(result.is_error, Some(true));
    let id = result.structured_content.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(harness.finished(&id).await.state, TaskState::Succeeded);
    assert_eq!(
        harness.client.task(&id).await.unwrap().reasoning_effort,
        Some("high".to_owned())
    );
    let found = service.call_tool(CallToolRequestParams::new("session_list").with_arguments(
        serde_json::json!({"cwd":harness.workspace,"cli_id":"codex","query":"mcp context","limit":1}).as_object().unwrap().clone()
    )).await.unwrap();
    assert_ne!(found.is_error, Some(true));
    let found: SessionList = serde_json::from_value(found.structured_content.unwrap()).unwrap();
    assert_eq!(found.sessions.len(), 1);
    assert_eq!(found.sessions[0].id, id);
    let detail = service
        .call_tool(
            CallToolRequestParams::new("session_get").with_arguments(
                serde_json::json!({"session_id":found.sessions[0].id})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap();
    assert_ne!(detail.is_error, Some(true));
    let detail: SessionDetail = serde_json::from_value(detail.structured_content.unwrap()).unwrap();
    assert_eq!(detail.tasks.len(), 1);
    assert!(detail.session.has_native_session);
    let mut request = harness.continuation(&detail.session.latest_task_id, "recall");
    request.reasoning_effort = Some("low".to_owned());
    let result = service
        .call_tool(
            CallToolRequestParams::new("task_resume").with_arguments(
                serde_json::to_value(request)
                    .unwrap()
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap();
    assert_ne!(result.is_error, Some(true));
    let next = result.structured_content.unwrap();
    assert_eq!(next["parent_task_id"], id);
    assert_eq!(next["session_id"], id);
    assert_eq!(next["reasoning_effort"], "low");
    assert_eq!(
        harness.finished(next["id"].as_str().unwrap()).await.output,
        "mcp context"
    );
    let directory = harness
        .client
        .sessions(&ListSessionsRequest::default())
        .await
        .unwrap();
    assert_eq!(directory.sessions.len(), 1);
    assert_eq!(directory.sessions[0].task_count, 2);
    assert_eq!(
        directory.sessions[0].latest_task_id,
        next["id"].as_str().unwrap()
    );
    let history = harness.client.connection_history().await.unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].event.transport, "http");
    assert!(history[0].event.client_id.is_none());
    let statuses = harness.client.connections().await.unwrap();
    let codex = statuses
        .iter()
        .find(|client| client.id == CliId::Codex)
        .unwrap();
    assert!(codex.diagnostics.connection.is_none());
    let task = codex.diagnostics.task.as_ref().unwrap();
    assert_eq!(task.task_id, next["id"].as_str().unwrap());
    assert_eq!(task.state, TaskState::Succeeded);
    service.cancel().await.unwrap();
    harness.close().await;
}

#[tokio::test]
async fn service_lock_shutdown_and_restart_preserve_records() {
    let harness = Harness::new().await;
    let data = harness.dir.path().join("data");
    let error = tokio::time::timeout(Duration::from_secs(5), pivor_service::serve(data.clone()))
        .await
        .expect("Service lock check timed out")
        .unwrap_err();
    assert_eq!(error.code, "already_running");
    let task = harness
        .client
        .start(&harness.request("sleep"))
        .await
        .unwrap();
    assert_eq!(
        pivor_client::stop_running_service(&data, false)
            .await
            .unwrap_err()
            .code,
        "active_tasks_running"
    );
    assert_eq!(harness.client.health().await.unwrap().active_tasks, 1);
    harness.client.shutdown().await.unwrap();
    harness.server.await.unwrap().unwrap();
    let server = tokio::spawn(pivor_service::serve(data.clone()));
    let client = connect(&data).await;
    assert_eq!(
        client.task(&task.id).await.unwrap().state,
        TaskState::Cancelled
    );
    assert_eq!(client.settings().await.unwrap().workspaces.len(), 1);
    client.shutdown().await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("Service shutdown timed out")
        .unwrap()
        .unwrap();
}

fn record_unfinished_task(
    data_dir: &std::path::Path,
    ipc: &IpcDirectory,
    task_id: &str,
) -> rusqlite::Connection {
    let connection = rusqlite::Connection::open(data_dir.join("pivor.sqlite3")).unwrap();
    assert_eq!(
        connection
            .execute(
                "UPDATE tasks
                 SET data=json_set(data,'$.state','running','$.finished_at',NULL,'$.exit_code',NULL)
                 WHERE id=?1",
                [task_id],
            )
            .unwrap(),
        1
    );
    std::fs::remove_file(ipc.0.join(format!("{task_id}.done"))).unwrap();
    connection
}

#[tokio::test]
async fn service_recovers_once_before_publishing_discovery() {
    let harness = Harness::new().await;
    let task = handoff::start(&harness, "recover during startup").await;
    harness.client.shutdown().await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), harness.server)
        .await
        .expect("Service shutdown timed out")
        .unwrap()
        .unwrap();
    let data = harness.dir.path().join("data");
    let marker = harness.ipc.0.join(format!("{}.done", task.id));
    let runtime = data.join("runtime.json");
    let connection = record_unfinished_task(&data, &harness.ipc, &task.id);
    connection
        .execute(
            "INSERT INTO task_processes(task_id,pid) VALUES(?1,?2)",
            rusqlite::params![task.id, std::process::id()],
        )
        .unwrap();

    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(data.join("service.lock"))
        .unwrap();
    fs2::FileExt::try_lock_exclusive(&lock).unwrap();
    let error = tokio::time::timeout(Duration::from_secs(5), pivor_service::serve(data.clone()))
        .await
        .expect("Service lock check timed out")
        .unwrap_err();
    assert_eq!(error.code, "already_running");
    assert!(!runtime.exists());
    assert!(!marker.exists());
    drop(lock);

    let server = tokio::spawn(pivor_service::serve(data.clone()));
    tokio::time::timeout(Duration::from_secs(5), async {
        while !runtime.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let state: String = connection
        .query_row(
            "SELECT json_extract(data,'$.state') FROM tasks WHERE id=?1",
            [&task.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(state, "interrupted");
    let done: Value = serde_json::from_slice(&std::fs::read(marker).unwrap()).unwrap();
    assert_eq!(done["state"], "interrupted");
    let client = connect(&data).await;
    assert_eq!(client.health().await.unwrap().active_tasks, 0);
    client.shutdown().await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("Service shutdown timed out")
        .unwrap()
        .unwrap();

    let log = std::fs::read_to_string(pivor_client::app_log::path(&data)).unwrap();
    let message = format!(
        "Could not verify the identity of the leftover process group | task_id={}",
        task.id
    );
    assert_eq!(log.matches(&message).count(), 1);
}

#[tokio::test]
async fn recovery_write_failure_prevents_service_publication() {
    let harness = Harness::new().await;
    let task = handoff::start(&harness, "reject recovery write").await;
    harness.client.shutdown().await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), harness.server)
        .await
        .expect("Service shutdown timed out")
        .unwrap()
        .unwrap();
    let data = harness.dir.path().join("data");
    let connection = record_unfinished_task(&data, &harness.ipc, &task.id);
    connection
        .execute_batch(
            "CREATE TRIGGER reject_recovery BEFORE UPDATE ON tasks
             WHEN json_extract(NEW.data,'$.state')='interrupted'
             BEGIN SELECT RAISE(ABORT,'fixture recovery rejected'); END",
        )
        .unwrap();

    let error = tokio::time::timeout(Duration::from_secs(5), pivor_service::serve(data.clone()))
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(error.code, "storage_error");
    assert!(!data.join("runtime.json").exists());
    assert!(!data.join("runtime.json.tmp").exists());
    assert!(!harness.ipc.0.join(format!("{}.done", task.id)).exists());
    let log = std::fs::read_to_string(pivor_client::app_log::path(&data)).unwrap();
    assert!(log.contains("Startup failed | Could not recover task execution | storage_error"));

    connection
        .execute_batch("DROP TRIGGER reject_recovery")
        .unwrap();
    let server = tokio::spawn(pivor_service::serve(data.clone()));
    let client = connect(&data).await;
    assert_eq!(
        client.task(&task.id).await.unwrap().state,
        TaskState::Interrupted
    );
    client.shutdown().await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("Service shutdown timed out")
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn desktop_exit_finishes_accepted_tasks_before_stopping() {
    let harness = Harness::new().await;
    let data = harness.dir.path().join("data");
    let request = harness.request("mcp-progress");
    let after_reopen = harness.request("progress");
    harness.client.shutdown().await.unwrap();
    harness.server.await.unwrap().unwrap();
    let session = pivor_client::desktop_session(&data).unwrap();
    let server = tokio::spawn(pivor_service::serve_desktop(data.clone()));
    let client = connect(&data).await;
    let snapshot = pivor_client::desktop_update_stop_snapshot(&data)
        .await
        .unwrap()
        .unwrap();
    assert!(snapshot.active_tasks.is_empty());
    let stop = StopServiceRequest {
        instance_id: snapshot.instance_id,
        active_task_ids: Vec::new(),
    };
    let task = client.start(&request).await.unwrap();
    wait_until_running(&client, &task.id).await;
    assert_eq!(
        pivor_client::stop_desktop_service_for_update(&data, Some(&stop))
            .await
            .unwrap_err()
            .code,
        "service_tasks_changed"
    );
    drop(session);
    assert_eq!(
        client.start(&request).await.unwrap_err().code,
        "service_stopping"
    );
    tokio::time::sleep(Duration::from_millis(650)).await;
    let reopened = pivor_client::desktop_session(&data).unwrap();
    let next = client.start(&after_reopen).await.unwrap();
    drop(reopened);
    tokio::time::timeout(Duration::from_secs(8), server)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let server = tokio::spawn(pivor_service::serve(data.clone()));
    let client = connect(&data).await;
    for id in [&task.id, &next.id] {
        assert_eq!(client.task(id).await.unwrap().state, TaskState::Succeeded);
    }
    client.shutdown().await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("Service shutdown timed out")
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn service_controls_require_current_instance_and_active_task_confirmation() {
    let harness = Harness::new().await;
    let data = harness.dir.path().join("data");
    let task = harness
        .client
        .start(&harness.request("sleep"))
        .await
        .unwrap();
    let status = harness.client.service_status().await.unwrap();
    assert!(status.health.started_at.is_some());
    assert!(
        status
            .recent_tasks
            .iter()
            .any(|current| current.id == task.id)
    );
    let mut request = StopServiceRequest {
        instance_id: "old-instance".into(),
        active_task_ids: vec![task.id.clone()],
    };
    assert_eq!(
        harness
            .client
            .stop_service(&request)
            .await
            .unwrap_err()
            .code,
        "instance_mismatch"
    );
    request.instance_id = status.health.instance_id.clone();
    request.active_task_ids.clear();
    assert_eq!(
        harness
            .client
            .stop_service(&request)
            .await
            .unwrap_err()
            .code,
        "service_tasks_changed"
    );
    let queued = harness
        .client
        .start(&harness.request("sleep"))
        .await
        .unwrap();
    request.active_task_ids = vec![task.id.clone()];
    assert_eq!(
        harness
            .client
            .stop_service(&request)
            .await
            .unwrap_err()
            .code,
        "service_tasks_changed"
    );
    request.active_task_ids.push(queued.id.clone());
    harness.client.stop_service(&request).await.unwrap();
    harness.server.await.unwrap().unwrap();
    let server = tokio::spawn(pivor_service::serve(data.clone()));
    let client = connect(&data).await;
    assert_ne!(
        client.service_status().await.unwrap().health.instance_id,
        status.health.instance_id
    );
    for id in [&task.id, &queued.id] {
        assert_eq!(client.task(id).await.unwrap().state, TaskState::Cancelled);
    }
    client.shutdown().await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("Service shutdown timed out")
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn task_start_and_resume_emit_wait_command_and_atomic_done_file() {
    let harness = Harness::new().await;
    #[cfg(unix)]
    let ipc = &harness.ipc.0;
    #[cfg(unix)]
    assert!(ipc.starts_with(format!("/tmp/pivor-ipc-{}", unsafe { libc::geteuid() })));
    let started = harness
        .client
        .start(&harness.request("hello"))
        .await
        .unwrap();
    #[cfg(unix)]
    {
        let command = started.wait_command.as_deref().unwrap();
        assert!(command.contains(ipc.to_str().unwrap()));
        assert!(command.contains(&format!("{}.done", started.id)));
        let output = tokio::time::timeout(
            Duration::from_secs(10),
            tokio::process::Command::new("sh")
                .args(["-c", command])
                .kill_on_drop(true)
                .output(),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(output.status.success());
        let payload: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(payload["id"], started.id);
        assert_eq!(payload["state"], "succeeded");
        assert_eq!(payload["exit_code"], 0);
        assert!(payload["output"].as_str().is_some());
    }
    #[cfg(unix)]
    let finished = harness.client.task(&started.id).await.unwrap();
    #[cfg(not(unix))]
    let finished = {
        assert!(started.wait_command.is_none());
        harness.finished(&started.id).await
    };
    assert_eq!(finished.state, TaskState::Succeeded);
    let resumed = harness
        .client
        .resume(&harness.continuation(&finished.id, "recall"))
        .await
        .unwrap();
    #[cfg(unix)]
    {
        let command = resumed.wait_command.as_deref().unwrap();
        assert!(command.contains(&format!("{}.done", resumed.id)));
        let output = tokio::time::timeout(
            Duration::from_secs(10),
            tokio::process::Command::new("sh")
                .args(["-c", command])
                .kill_on_drop(true)
                .output(),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(output.status.success());
        let payload: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(payload["id"], resumed.id);
        assert_eq!(payload["state"], "succeeded");
    }
    #[cfg(unix)]
    let continued = harness.client.task(&resumed.id).await.unwrap();
    #[cfg(not(unix))]
    let continued = {
        assert!(resumed.wait_command.is_none());
        harness.finished(&resumed.id).await
    };
    assert_eq!(continued.state, TaskState::Succeeded);
    for task in [&finished, &continued] {
        let payload = harness.completion(&task.id).await;
        assert_eq!(payload["id"], task.id);
        assert_eq!(payload["state"], "succeeded");
        assert_eq!(payload["exit_code"], 0);
        assert_eq!(payload["output"], task.output);
    }
    harness.close().await;
}

#[tokio::test]
async fn cancelled_tasks_write_completion_files_and_wait_commands_return_immediately() {
    let harness = Harness::new().await;
    let mut settings = harness.client.settings().await.unwrap();
    settings.max_concurrent_tasks = 1;
    harness.client.save_settings(&settings).await.unwrap();
    let running = harness
        .client
        .start(&harness.request("sleep"))
        .await
        .unwrap();
    wait_until_running(&harness.client, &running.id).await;
    let queued = harness
        .client
        .start(&harness.request("sleep"))
        .await
        .unwrap();
    assert_eq!(queued.state, TaskState::Queued);
    for task in [&queued, &running] {
        harness.client.cancel(&task.id).await.unwrap();
        let cancelled = harness.finished(&task.id).await;
        assert_eq!(cancelled.state, TaskState::Cancelled);
        if task.id == queued.id {
            assert!(cancelled.started_at.is_none());
        }
        #[cfg(unix)]
        {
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
            let payload: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(payload["id"], task.id);
            assert_eq!(payload["state"], "cancelled");
            assert!(output.stderr.is_empty());
        }
        #[cfg(not(unix))]
        assert!(task.wait_command.is_none());
        let payload = harness.completion(&task.id).await;
        assert_eq!(payload["id"], cancelled.id);
        assert_eq!(payload["state"], "cancelled");
        assert_eq!(payload["output"], cancelled.output);
    }
    harness.close().await;
}
