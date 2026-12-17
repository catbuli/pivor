use pivor_client::ServiceClient;
use pivor_service::mcp::tools_match_contract;
use rmcp::{ServiceExt, model::CallToolRequestParams};

async fn start_service(data: &std::path::Path) -> tokio::process::Child {
    let mut server = tokio::process::Command::new(env!("CARGO_BIN_EXE_pivor"))
        .arg("--data-dir")
        .arg(data)
        .arg("serve")
        .env("PIVOR_CLIENT_HOME", data.join("clients"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while ServiceClient::discover(data).await.is_err() {
            assert!(server.try_wait().unwrap().is_none());
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    server
}

#[tokio::test]
async fn offline_commands_never_launch_a_service() {
    for args in [
        &["mcp", "--client", "zcode"][..],
        &["mcp", "--client", "codex"],
        &["mcp", "--client", "antigravity"],
        &["mcp"],
        &["mcp-check"],
        &["connect", "--scan"],
        &["connect", "--client", "codex", "--check"],
        &["doctor"],
    ] {
        let directory = tempfile::tempdir().unwrap();
        let result = tokio::process::Command::new(env!("CARGO_BIN_EXE_pivor"))
            .arg("--data-dir")
            .arg(directory.path())
            .args(args)
            .env("PIVOR_CLIENT_HOME", directory.path().join("clients"))
            .stdin(std::process::Stdio::null())
            .output()
            .await
            .unwrap();
        assert!(!result.status.success(), "{args:?}");
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(error.contains("pivor serve"), "{args:?}: {error}");
        assert!(!directory.path().join("runtime.json").exists());
        assert!(!directory.path().join("pivor.sqlite3").exists());
        assert!(!directory.path().join("service.lock").exists());
    }
}

#[tokio::test]
async fn initialize_without_initialized_notification_is_not_connection_evidence() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let directory = tempfile::tempdir().unwrap();
    let _server = start_service(directory.path()).await;
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_pivor"))
        .arg("--data-dir")
        .arg(directory.path())
        .arg("mcp")
        .env_remove("PIVOR_PARENT_TASK_ID")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    input.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-03-26\",\"capabilities\":{},\"clientInfo\":{\"name\":\"unfinished-client\",\"version\":\"1\"}}}\n").await.unwrap();
    let mut response = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        output.read_line(&mut response),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        serde_json::from_str::<serde_json::Value>(&response)
            .unwrap()
            .get("result")
            .is_some()
    );
    drop(input);
    child.wait().await.unwrap();
    let client = ServiceClient::discover(directory.path()).await.unwrap();
    assert!(client.connection_history().await.unwrap().is_empty());
    client.shutdown().await.unwrap();
    for _ in 0..100 {
        if !directory.path().join("runtime.json").exists() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("service did not shut down")
}

#[tokio::test]
async fn inline_stdio_records_the_installed_source_once_and_refreshes_on_reconnect() {
    use pivor_core::{CliId, InstallMcpRequest, Settings};
    use rmcp::{
        ClientLifecycleMode, ClientServiceExt,
        model::{ClientConfig, Implementation, ProtocolVersion},
    };
    use std::{process::Stdio, time::Duration};
    use tokio::process::Command;

    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().canonicalize().unwrap();
    let mut server = start_service(&data).await;
    let client = ServiceClient::discover(&data).await.unwrap();
    let mut settings = Settings::default();
    for cli in &mut settings.clis {
        cli.executable = env!("CARGO_BIN_EXE_pivor").into();
    }
    client.save_settings(&settings).await.unwrap();
    let codex = client
        .connections()
        .await
        .unwrap()
        .into_iter()
        .find(|status| status.id == CliId::Codex)
        .unwrap();
    let installed = client
        .install_mcp(&InstallMcpRequest {
            target_cli_id: codex.id,
            expected_revision: codex.revision,
            replace: false,
            confirm_target: false,
        })
        .await
        .unwrap()
        .client;
    assert!(installed.config_key.is_some());
    assert!(installed.diagnostics.connection.is_none());

    let mut previous = None;
    for excluded in [
        Some("PIVOR_MCP_DIAGNOSTIC"),
        Some("PIVOR_PARENT_TASK_ID"),
        None,
        None,
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pivor"));
        command
            .arg("--data-dir")
            .arg(&data)
            .args(["mcp", "--client", "codex"])
            .env_remove("PIVOR_PARENT_TASK_ID")
            .env_remove("PIVOR_MCP_DIAGNOSTIC")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        if let Some(key) = excluded {
            command.env(key, "1");
        }
        let mut bridge = command.spawn().unwrap();
        let mcp = ClientConfig::new(Default::default(), Implementation::new("other-client", "5"))
            .serve_with_lifecycle(
                (bridge.stdout.take().unwrap(), bridge.stdin.take().unwrap()),
                ClientLifecycleMode::Discover {
                    preferred_versions: vec![ProtocolVersion::V_2026_07_28],
                },
            )
            .await
            .unwrap();
        let discovered = client.connection_history().await.unwrap();
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(tools_match_contract(&mcp.list_all_tools().await.unwrap()));
        let query = mcp
            .call_tool(
                CallToolRequestParams::new("session_list").with_arguments(Default::default()),
            )
            .await
            .unwrap();
        assert_eq!(
            query.structured_content.unwrap()["sessions"],
            serde_json::json!([])
        );
        mcp.cancel().await.unwrap();
        assert!(bridge.wait().await.unwrap().success());
        let history = client.connection_history().await.unwrap();
        if excluded.is_some() {
            assert!(discovered.is_empty() && history.is_empty());
            continue;
        }
        assert_eq!(discovered.len(), 1);
        assert_eq!(history.len(), 1);
        let record = &history[0];
        assert_eq!(record.connected_at, discovered[0].connected_at);
        assert_ne!(previous.as_ref(), Some(&record.connected_at));
        previous = Some(record.connected_at.clone());
        assert_eq!(record.event.client_id, Some(CliId::Codex));
        assert_eq!(record.event.config_key, installed.config_key);
        assert_eq!(record.event.transport, "stdio");
        assert_eq!(record.event.client_name, "other-client");
        assert_eq!(record.event.client_version, "5");
    }
    let doctor = Command::new(env!("CARGO_BIN_EXE_pivor"))
        .arg("--data-dir")
        .arg(&data)
        .arg("doctor")
        .output()
        .await
        .unwrap();
    assert!(doctor.status.success());
    let report: serde_json::Value = serde_json::from_slice(&doctor.stdout).unwrap();
    let history = &report["connection_history"];
    assert_eq!(history[0]["connected_at"], previous.unwrap());
    assert_eq!(
        report["connections"].as_array().unwrap().len(),
        CliId::ALL.len()
    );
    for status in report["connections"].as_array().unwrap() {
        let diagnostics = &status["diagnostics"];
        if status["id"] == "codex" {
            assert_eq!(diagnostics["connection"], history[0]);
        } else {
            assert!(diagnostics["connection"].is_null());
        }
        assert!(diagnostics["protocol"].is_null() && diagnostics["task"].is_null());
    }
    client.shutdown().await.unwrap();
    assert!(server.wait().await.unwrap().success());
}

#[tokio::test]
async fn stdio_bridge_uses_running_service_and_disconnect_keeps_it_alive() {
    let directory = tempfile::tempdir().unwrap();
    let _server = start_service(directory.path()).await;
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_pivor"));
    command
        .arg("--data-dir")
        .arg(directory.path())
        .arg("mcp")
        .env_remove("PIVOR_PARENT_TASK_ID")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn().unwrap();
    let service =
        ().serve((child.stdout.take().unwrap(), child.stdin.take().unwrap()))
            .await
            .unwrap();
    let tools = service.list_tools(Default::default()).await.unwrap().tools;
    assert!(tools_match_contract(&tools));
    assert_eq!(tools.len(), 12);
    for tool in &tools {
        let fields = &tool.input_schema["properties"];
        assert_eq!(
            fields.get("response_mode").is_some(),
            tool.name.starts_with("task_")
        );
        assert!(fields.get("caller").is_none());
        assert!(fields.get("request").is_none());
        if tool.name.starts_with("task_") {
            assert_eq!(
                fields["response_mode"]["enum"],
                serde_json::json!(["full", "compact"])
            );
            assert_eq!(fields["response_mode"]["default"], "full");
        }
    }
    for name in ["task_start", "task_handoff", "session_list"] {
        let tool = tools.iter().find(|tool| tool.name == name).unwrap();
        assert!(tool.input_schema["properties"]["cli_id"].is_object());
        assert!(tool.input_schema["properties"]["agent_id"].is_object());
    }
    let models = tools.iter().find(|tool| tool.name == "cli_models").unwrap();
    assert!(models.input_schema["properties"]["cli_id"].is_object());
    assert!(models.input_schema["properties"]["model"].is_object());
    assert!(models.input_schema["properties"].get("agent_id").is_none());
    assert!(
        !models.input_schema["required"]
            .as_array()
            .unwrap()
            .iter()
            .any(|field| field == "model")
    );
    let resume = tools
        .iter()
        .find(|tool| tool.name == "task_resume")
        .unwrap();
    assert!(resume.input_schema["properties"].get("agent_id").is_none());
    assert!(resume.input_schema["properties"].get("cli_id").is_none());
    let agents = service
        .call_tool(CallToolRequestParams::new("agent_list"))
        .await
        .unwrap();
    assert_ne!(agents.is_error, Some(true));
    let agents: Vec<pivor_core::AgentStatus> =
        serde_json::from_str(&agents.content[0].as_text().unwrap().text).unwrap();
    assert!(agents.is_empty());
    for name in ["task_start", "task_resume", "task_handoff"] {
        let tool = tools.iter().find(|tool| tool.name == name).unwrap();
        assert!(tool.input_schema["properties"]["reasoning_effort"].is_object());
        assert!(tool.input_schema["properties"]["files"].is_object());
        assert!(tool.input_schema["properties"]["output_schema"].is_object());
    }
    let handoff = tools
        .iter()
        .find(|tool| tool.name == "task_handoff")
        .unwrap();
    let properties = &handoff.input_schema["properties"];
    for name in [
        "source_task_id",
        "workspace",
        "permission",
        "include_prompt",
        "include_output",
        "include_changes",
    ] {
        assert!(properties[name].is_object());
    }
    assert!(properties.get("caller").is_none());
    assert!(properties.get("cwd").is_none());
    let missing = service
        .call_tool(
            CallToolRequestParams::new("task_handoff").with_arguments(
                serde_json::json!({"source_task_id":"missing","cli_id":"claude","prompt":"Review"})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap();
    assert_eq!(missing.is_error, Some(true));
    assert_eq!(
        missing.structured_content.unwrap()["code"],
        "task_not_found"
    );
    let result = service
        .call_tool(CallToolRequestParams::new("cli_list"))
        .await
        .unwrap();
    assert_ne!(result.is_error, Some(true));
    let clis: Vec<pivor_core::CliStatus> =
        serde_json::from_str(&result.content[0].as_text().unwrap().text).unwrap();
    assert!(clis[0].capabilities.reasoning_override);
    assert!(clis[0].capabilities.reasoning_efforts.is_empty());
    let sessions = service
        .call_tool(CallToolRequestParams::new("session_list").with_arguments(Default::default()))
        .await
        .unwrap();
    assert_ne!(sessions.is_error, Some(true));
    assert_eq!(
        sessions.structured_content.unwrap()["sessions"],
        serde_json::json!([])
    );
    let missing = service
        .call_tool(
            CallToolRequestParams::new("session_get").with_arguments(
                serde_json::json!({"session_id":"missing"})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap();
    assert_eq!(missing.is_error, Some(true));
    assert_eq!(
        missing.structured_content.unwrap()["code"],
        "session_not_found"
    );
    service.cancel().await.unwrap();
    child.wait().await.unwrap();
    let client = ServiceClient::discover(directory.path()).await.unwrap();
    let history = client.connection_history().await.unwrap();
    assert_eq!(history.len(), 1);
    assert!(history[0].event.client_id.is_none());
    assert_eq!(history[0].event.transport, "stdio");
    let listed = tokio::process::Command::new(env!("CARGO_BIN_EXE_pivor"))
        .arg("--data-dir")
        .arg(directory.path())
        .args([
            "sessions", "--agent", "agt_none", "--cli", "codex", "--limit", "1",
        ])
        .output()
        .await
        .unwrap();
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let listed: pivor_core::SessionList = serde_json::from_slice(&listed.stdout).unwrap();
    assert!(listed.sessions.is_empty());
    assert_eq!(
        client.clis().await.unwrap().len(),
        pivor_core::CliId::ALL.len()
    );
    client.shutdown().await.unwrap();
    for _ in 0..100 {
        if !directory.path().join("runtime.json").exists() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("service did not shut down")
}

#[tokio::test]
async fn delegated_stdio_client_cannot_dispatch_recursively() {
    let directory = tempfile::tempdir().unwrap();
    let _server = start_service(directory.path()).await;
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_pivor"));
    command
        .arg("--data-dir")
        .arg(directory.path())
        .arg("mcp")
        .env("PIVOR_PARENT_TASK_ID", "parent-task")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn().unwrap();
    let service =
        ().serve((child.stdout.take().unwrap(), child.stdin.take().unwrap()))
            .await
            .unwrap();
    for (name, arguments) in [
        (
            "task_start",
            serde_json::json!({"cli_id":"codex","cwd":"/workspace","prompt":"test"}),
        ),
        (
            "task_resume",
            serde_json::json!({"task_id":"parent-task","prompt":"test"}),
        ),
        (
            "task_handoff",
            serde_json::json!({"source_task_id":"parent-task","cli_id":"claude","prompt":"test"}),
        ),
    ] {
        let result = service
            .call_tool(
                CallToolRequestParams::new(name)
                    .with_arguments(arguments.as_object().unwrap().clone()),
            )
            .await
            .unwrap();
        assert_eq!(result.is_error, Some(true));
        assert_eq!(
            result.structured_content.unwrap()["code"],
            "nested_dispatch_denied"
        );
    }
    service.cancel().await.unwrap();
    child.wait().await.unwrap();
    ServiceClient::discover(directory.path())
        .await
        .unwrap()
        .shutdown()
        .await
        .unwrap();
    for _ in 0..100 {
        if !directory.path().join("runtime.json").exists() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("service did not shut down")
}

#[cfg(unix)]
#[tokio::test]
async fn stdio_bridge_delivers_progress_only_for_a_request_token() {
    use pivor_core::{CliId, StartTaskRequest, TaskState};
    use serde_json::{Value, json};
    use std::{os::unix::fs::PermissionsExt, process::Stdio, time::Duration};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let directory = tempfile::tempdir().unwrap();
    let workspace = directory.path().join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    let fixture = directory.path().join("codex");
    std::fs::write(
        &fixture,
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then
    printf '%s\n' 'codex fixture'
    exit 0
fi
printf '%s\n' '{"type":"thread.started","thread_id":"stdio-fixture"}'
sleep 0.5
printf '%s\n' '{"type":"item.started","item":{"id":"stdio-step","type":"command_execution","command":"stdio fixture check"}}'
sleep 0.6
printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"ready"}}'
printf '%s\n' '{"type":"turn.completed"}'
"#,
    )
    .unwrap();
    std::fs::set_permissions(&fixture, std::fs::Permissions::from_mode(0o700)).unwrap();
    let data = directory.path().join("data");
    let _server = start_service(&data).await;
    let mut bridge = tokio::process::Command::new(env!("CARGO_BIN_EXE_pivor"))
        .arg("--data-dir")
        .arg(&data)
        .arg("mcp")
        .env_remove("PIVOR_PARENT_TASK_ID")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = bridge.stdin.take().unwrap();
    let mut output = BufReader::new(bridge.stdout.take().unwrap()).lines();
    input.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-03-26\",\"capabilities\":{},\"clientInfo\":{\"name\":\"stdio-progress\",\"version\":\"1\"}}}\n").await.unwrap();
    let response = tokio::time::timeout(Duration::from_secs(5), output.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let initialized: Value = serde_json::from_str(&response).unwrap();
    assert!(initialized["result"]["capabilities"]["prompts"].is_object());
    input
        .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n")
        .await
        .unwrap();

    let client = ServiceClient::discover(&data).await.unwrap();
    let mut settings = client.settings().await.unwrap();
    settings.clis[0].executable = fixture.to_string_lossy().into_owned();
    client.save_settings(&settings).await.unwrap();
    let request: StartTaskRequest = serde_json::from_value(json!({
        "cli_id": CliId::Codex, "cwd": workspace, "prompt":"stdio progress"
    }))
    .unwrap();
    for (id, with_token) in [(2, true), (3, false)] {
        let task = client.start(&request).await.unwrap();
        let mut params =
            json!({"name":"task_wait","arguments":{"task_id":task.id,"timeout_secs":5}});
        if with_token {
            params["_meta"] = json!({"progressToken":42});
            params["arguments"]["response_mode"] = "compact".into();
        }
        let call = json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":params});
        input
            .write_all(format!("{call}\n").as_bytes())
            .await
            .unwrap();

        let (response, progress) = tokio::time::timeout(Duration::from_secs(8), async {
            let mut progress = Vec::new();
            while let Some(line) = output.next_line().await.unwrap() {
                let message: Value = serde_json::from_str(&line).unwrap();
                if message["id"] == id {
                    return (message, progress);
                }
                assert_eq!(message["method"], "notifications/progress");
                assert_eq!(message["params"]["progressToken"], 42);
                assert_eq!(
                    message["params"]["progress"].as_f64(),
                    Some((progress.len() + 1) as f64)
                );
                assert!(message["params"].get("total").is_none());
                progress.push(message["params"]["message"].as_str().unwrap().to_owned());
            }
            panic!("bridge closed before returning task_wait")
        })
        .await
        .unwrap();
        assert_eq!(
            response["result"]["structuredContent"]["state"],
            json!(TaskState::Succeeded)
        );
        if with_token {
            assert!(
                response["result"]["structuredContent"]
                    .get("output")
                    .is_none()
            );
            assert_eq!(
                response["result"]["structuredContent"]["next"],
                "task_result"
            );
            assert!(response.to_string().len() < 2048);
            assert!(
                progress
                    .iter()
                    .any(|message| message.contains("stdio fixture check"))
            );
            assert_eq!(progress.last().map(String::as_str), Some("Completed"));
        } else {
            assert_eq!(response["result"]["structuredContent"]["output"], "ready");
            assert!(progress.is_empty());
        }
    }
    drop(input);
    bridge.wait().await.unwrap();
    client.shutdown().await.unwrap();
    tokio::time::timeout(Duration::from_secs(4), async {
        while data.join("runtime.json").exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
}
