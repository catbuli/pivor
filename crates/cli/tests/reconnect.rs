use pivor_client::ServiceClient;
use pivor_core::*;
use rmcp::{ServiceExt, model::CallToolRequestParams};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::process::{Child, Command};

fn spawn_server(data: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_pivor"))
        .arg("--data-dir")
        .arg(data)
        .arg("serve")
        .env("PIVOR_CLIENT_HOME", data.join("clients"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .unwrap()
}

async fn connect(data: &Path) -> ServiceClient {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(client) = ServiceClient::discover(data).await {
                break client;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn existing_stdio_bridge_and_client_reconnect_after_service_restart() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let data = root.join("data");
    let workspace = root.join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    let mut server = spawn_server(&data);
    let client = connect(&data).await;
    let cloned = client.clone();
    let original_instance = client.health().await.unwrap().instance_id;
    let mut settings = Settings {
        workspaces: vec![workspace.to_string_lossy().into_owned()],
        ..Default::default()
    };
    for cli in &mut settings.clis {
        cli.enabled = cli.id == CliId::Codex;
        cli.executable = env!("CARGO_BIN_EXE_pivor").into();
    }
    let settings = client.save_settings(&settings).await.unwrap();
    let mut bridge = Command::new(env!("CARGO_BIN_EXE_pivor"))
        .arg("--data-dir")
        .arg(&data)
        .args(["mcp", "--client", "antigravity"])
        .env_remove("PIVOR_PARENT_TASK_ID")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mcp =
        ().serve((bridge.stdout.take().unwrap(), bridge.stdin.take().unwrap()))
            .await
            .unwrap();
    let before = mcp
        .call_tool(CallToolRequestParams::new("cli_list"))
        .await
        .unwrap();
    assert_ne!(before.is_error, Some(true));
    client.shutdown().await.unwrap();
    assert!(server.wait().await.unwrap().success());
    let offline = mcp
        .call_tool(CallToolRequestParams::new("cli_list"))
        .await
        .unwrap();
    assert_eq!(offline.is_error, Some(true));
    assert_eq!(
        offline.structured_content.unwrap()["code"],
        "service_unavailable"
    );
    let request = StartTaskRequest {
        cli_id: Some(CliId::Codex),
        agent_id: None,
        cwd: workspace.to_string_lossy().into_owned(),
        worktree: None,
        prompt: "Unique task after service restart".into(),
        files: None,
        output_schema: None,
        model: None,
        reasoning_effort: None,
        permission: None,
        caller: None,
        timeout_secs: Some(5),
        idempotency_key: None,
    };
    assert_eq!(
        client.start(&request).await.unwrap_err().code,
        "service_unavailable"
    );
    let desktop_session = pivor_client::desktop_session(&data).unwrap();
    let executable = root.join(if cfg!(windows) { "pivor.exe" } else { "pivor" });
    std::fs::copy(env!("CARGO_BIN_EXE_pivor"), &executable).unwrap();
    server = Command::new(&executable)
        .arg("--data-dir")
        .arg(&data)
        .args(["serve", "--desktop"])
        .env("PIVOR_CLIENT_HOME", data.join("clients"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let ready = connect(&data).await;
    let health = ready.health().await.unwrap();
    assert_ne!(health.instance_id, original_instance);
    assert_eq!(health.origin, ServiceOrigin::Desktop);
    assert_eq!(
        std::fs::canonicalize(health.mcp_command.unwrap()).unwrap(),
        executable.canonicalize().unwrap()
    );
    let sessions = mcp
        .call_tool(CallToolRequestParams::new("session_list").with_arguments(Default::default()))
        .await
        .unwrap();
    assert_ne!(sessions.is_error, Some(true), "{sessions:?}");
    assert_eq!(
        sessions.structured_content.unwrap()["sessions"],
        serde_json::json!([])
    );
    client.save_settings(&settings).await.unwrap();
    let (clis, health) = tokio::join!(cloned.clis(), client.health());
    assert_eq!(clis.unwrap().len(), CliId::ALL.len());
    assert_ne!(health.unwrap().instance_id, original_instance);
    let after = mcp
        .call_tool(CallToolRequestParams::new("cli_list"))
        .await
        .unwrap();
    assert_ne!(after.is_error, Some(true));
    let started = mcp
        .call_tool(
            CallToolRequestParams::new("task_start").with_arguments(
                serde_json::to_value(&request)
                    .unwrap()
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap();
    assert_ne!(started.is_error, Some(true), "{started:?}");
    let started: TaskRecord = serde_json::from_value(started.structured_content.unwrap()).unwrap();
    let tasks = cloned.tasks().await.unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].id, started.id);
    let sessions = client
        .sessions(&ListSessionsRequest {
            query: Some("Unique task".into()),
            page: None,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(sessions.sessions.len(), 1);
    let detail = mcp
        .call_tool(
            CallToolRequestParams::new("session_get").with_arguments(
                serde_json::json!({"session_id": started.session_id, "limit": 1})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap();
    assert_ne!(detail.is_error, Some(true));
    assert_eq!(
        detail.structured_content.unwrap()["session"]["latest_task_id"],
        started.id
    );
    mcp.cancel().await.unwrap();
    assert!(bridge.wait().await.unwrap().success());
    let finished = client
        .wait(&WaitTaskRequest {
            task_id: started.id,
            timeout_secs: Some(10),
        })
        .await
        .unwrap();
    assert!(finished.state.is_terminal());
    client.shutdown().await.unwrap();
    assert!(server.wait().await.unwrap().success());
    drop(desktop_session);
}

#[tokio::test]
async fn changed_discovery_is_validated_before_sending_business_requests() {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let mut server = spawn_server(&data);
    let client = connect(&data).await;
    let runtime = data.join("runtime.json");
    let original = std::fs::read(&runtime).unwrap();
    let discovery: Discovery = serde_json::from_slice(&original).unwrap();
    let replacement = Settings {
        workspaces: vec![directory.path().to_string_lossy().into_owned()],
        ..Default::default()
    };
    let mut remote = discovery.clone();
    remote.endpoint = "http://192.0.2.1:1".into();
    let mut incompatible = discovery.clone();
    incompatible.api_version += 1;
    let mut wrong_instance = discovery.clone();
    wrong_instance.instance_id = "different-instance".into();
    let mut wrong_token = discovery.clone();
    wrong_token.token = "invalid-local-test-token".into();
    for (changed, expected) in [
        (remote, "incompatible_service"),
        (incompatible, "incompatible_service"),
        (wrong_instance, "instance_mismatch"),
        (wrong_token, "unauthorized"),
    ] {
        std::fs::write(&runtime, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_eq!(
            client.save_settings(&replacement).await.unwrap_err().code,
            expected
        );
        assert_eq!(
            client
                .sessions(&ListSessionsRequest::default())
                .await
                .unwrap_err()
                .code,
            expected
        );
        std::fs::write(&runtime, &original).unwrap();
        assert!(client.settings().await.unwrap().workspaces.is_empty());
    }
    std::fs::write(&runtime, b"{").unwrap();
    assert_eq!(client.clis().await.unwrap_err().code, "invalid_discovery");
    std::fs::write(&runtime, original).unwrap();
    assert_eq!(client.clis().await.unwrap().len(), CliId::ALL.len());
    client.shutdown().await.unwrap();
    assert!(server.wait().await.unwrap().success());
}
