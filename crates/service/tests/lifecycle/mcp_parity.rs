use super::*;
use pivor_service::mcp::{Backend, PivorMcp};
use rmcp::model::{CallToolResult, ClientConfig, Implementation};
use tokio::task::JoinHandle;

type McpClient = RunningService<RoleClient, ClientConfig>;

struct Transports {
    http: McpClient,
    remote: McpClient,
    worker: JoinHandle<()>,
}

impl Transports {
    async fn new(harness: &Harness) -> Self {
        let identity = ClientConfig::new(
            Default::default(),
            Implementation::new("Parity fixture", "1"),
        );
        let http = harness.mcp_with(identity.clone()).await;
        let (server, client) = tokio::io::duplex(131072);
        let remote = PivorMcp::new(Backend::Remote(harness.client.clone()));
        let worker = tokio::spawn(async move {
            remote.serve(server).await.unwrap().waiting().await.unwrap();
        });
        let remote = identity.serve(client).await.unwrap();
        Self {
            http,
            remote,
            worker,
        }
    }

    async fn close(self) {
        self.http.cancel().await.unwrap();
        self.remote.cancel().await.unwrap();
        self.worker.await.unwrap();
    }
}

async fn call(client: &McpClient, tool: &'static str, arguments: &Value) -> CallToolResult {
    client
        .call_tool(
            CallToolRequestParams::new(tool).with_arguments(arguments.as_object().unwrap().clone()),
        )
        .await
        .unwrap()
}

async fn success(client: &McpClient, tool: &'static str, arguments: &Value) -> Value {
    let result = call(client, tool, arguments).await;
    assert_eq!(result.is_error, Some(false), "{result:?}");
    result.structured_content.unwrap()
}

fn id(task: &Value) -> &str {
    task["id"].as_str().unwrap()
}

fn assert_dispatch_identity(first: &Value, replay: &Value) {
    for field in [
        "id",
        "session_id",
        "parent_task_id",
        "agent_id",
        "agent_name",
        "agent_fallback_reason",
        "permission",
        "caller",
    ] {
        assert_eq!(first[field], replay[field], "{field}");
    }
    assert_eq!(
        first["permission_context"]["source"],
        replay["permission_context"]["source"]
    );
    assert_eq!(first["dispatch_created"], true);
    assert_eq!(replay["dispatch_created"], false);
}

async fn start_replay(http_first: bool) {
    let harness = Harness::new().await;
    let clients = Transports::new(&harness).await;
    let (first, second) = if http_first {
        (&clients.http, &clients.remote)
    } else {
        (&clients.remote, &clients.http)
    };
    let mut request = harness.request("dependency-gate");
    request.idempotency_key = Some("cross-transport-start".into());
    let mut args = serde_json::to_value(&request).unwrap();
    let created = success(first, "task_start", &args).await;
    wait_until_running(&harness.client, id(&created)).await;
    let replay = success(second, "task_start", &args).await;
    assert_dispatch_identity(&created, &replay);
    assert_eq!(created["caller"], "Parity fixture");
    assert_eq!(replay["session_id"], replay["id"]);
    assert_eq!(replay["permission"], "read_only");
    assert_eq!(replay["permission_context"]["source"], "settings");
    args["response_mode"] = "compact".into();
    let compact = success(second, "task_start", &args).await;
    assert_eq!(compact["id"], created["id"]);
    assert_eq!(compact["permission_source"], "settings");
    assert!(compact.get("dispatch_created").is_none());
    #[cfg(unix)]
    {
        let full_command = created["wait_command"].as_str().unwrap();
        assert_eq!(replay["wait_command"], full_command);
        let compact_command = compact["wait_command"].as_str().unwrap();
        assert!(compact_command.starts_with(full_command));
        assert!(compact_command.contains(r#"{"ready":true}"#));
    }
    std::fs::write(
        harness
            .workspace
            .join(format!("fixture-release-{}", id(&created))),
        "",
    )
    .unwrap();
    let finished = harness.finished(id(&created)).await;
    assert_eq!(finished.state, TaskState::Succeeded);
    args["response_mode"] = "full".into();
    let settled = success(second, "task_start", &args).await;
    assert_dispatch_identity(&created, &settled);
    assert_eq!(
        settled["provider_session_id"],
        json!(finished.provider_session_id)
    );
    assert_eq!(harness.client.tasks().await.unwrap().len(), 1);
    let database =
        rusqlite::Connection::open(harness.dir.path().join("data/pivor.sqlite3")).unwrap();
    let canonical: String = database
        .query_row(
            "SELECT request FROM tasks WHERE id=?1",
            [id(&created)],
            |row| row.get(0),
        )
        .unwrap();
    let canonical: Value = serde_json::from_str(&canonical).unwrap();
    assert_eq!(canonical["idempotency_key"], "cross-transport-start");
    assert!(canonical.get("response_mode").is_none());
    assert!(canonical.get("wait_command").is_none());
    clients.close().await;
    harness.close().await;
}

#[tokio::test]
async fn http_start_replays_through_remote_mcp() {
    start_replay(true).await;
}

#[tokio::test]
async fn remote_start_replays_through_http_mcp() {
    start_replay(false).await;
}

#[tokio::test]
async fn cross_transport_resume_preserves_latest_turn_and_identity() {
    let harness = Harness::new().await;
    let mut settings = harness.client.settings().await.unwrap();
    let agent_id = AgentId("agt_parity".into());
    settings.agents.push(AgentConfig {
        id: agent_id.clone(),
        name: "Parity reviewer".into(),
        cli_id: CliId::Codex,
        enabled: true,
        description: None,
        model: None,
        reasoning_effort: None,
        permission: Some(PermissionMode::ReadOnly),
        worktree: None,
        instructions: None,
    });
    harness.client.save_settings(&settings).await.unwrap();
    let clients = Transports::new(&harness).await;
    let original = success(
        &clients.http,
        "task_start",
        &json!({
            "agent_id": agent_id,
            "cwd": harness.workspace,
            "prompt": "remember:parity context"
        }),
    )
    .await;
    assert_eq!(original["agent_id"], json!(agent_id));
    assert_eq!(original["agent_name"], "Parity reviewer");
    let source = harness.finished(id(&original)).await;
    assert_eq!(source.state, TaskState::Succeeded);

    let args = json!({
        "task_id": source.id, "prompt": "recall", "idempotency_key": "parity-resume"
    });
    let receipt = success(&clients.remote, "task_resume", &args).await;
    let resumed = harness.finished(id(&receipt)).await;
    assert_eq!(resumed.state, TaskState::Succeeded);
    let replay = success(&clients.http, "task_resume", &args).await;
    assert_dispatch_identity(&receipt, &replay);
    assert_eq!(replay["agent_id"], json!(agent_id));
    assert_eq!(replay["agent_name"], "Parity reviewer");
    assert_eq!(replay["parent_task_id"], source.id);
    assert_eq!(replay["session_id"], source.session_id);
    assert_eq!(
        replay["provider_session_id"],
        json!(source.provider_session_id)
    );
    assert_eq!(resumed.output, "parity context");

    settings = harness.client.settings().await.unwrap();
    settings.agents.clear();
    harness.client.save_settings(&settings).await.unwrap();
    let args = json!({"task_id":resumed.id,"prompt":"recall","idempotency_key":"parity-fallback"});
    let fallback = success(&clients.http, "task_resume", &args).await;
    let finished = harness.finished(id(&fallback)).await;
    assert_eq!(finished.state, TaskState::Succeeded);
    let replay = success(&clients.remote, "task_resume", &args).await;
    assert_dispatch_identity(&fallback, &replay);
    assert_eq!(replay["agent_fallback_reason"], "deleted");
    assert!(replay.get("agent_id").is_none());
    assert!(replay.get("agent_name").is_none());
    assert_eq!(replay["parent_task_id"], resumed.id);
    assert_eq!(replay["session_id"], source.session_id);
    assert_eq!(
        replay["provider_session_id"],
        json!(source.provider_session_id)
    );
    let mut compact = args.clone();
    compact["response_mode"] = "compact".into();
    let (http, remote) = tokio::join!(
        success(&clients.http, "task_resume", &compact),
        success(&clients.remote, "task_resume", &compact),
    );
    assert_eq!(http["permission_source"], "resume_fallback");
    assert_eq!(http, remote);
    assert_error_parity(
        &clients,
        "task_resume",
        &json!({"task_id":source.id,"prompt":"old turn"}),
        "session_advanced",
    )
    .await;
    assert_eq!(harness.client.tasks().await.unwrap().len(), 3);
    clients.close().await;
    harness.close().await;
}

#[tokio::test]
async fn cross_transport_handoff_reuses_the_registered_plan() {
    let harness = Harness::with_prerequisite(Some("dependency-gate")).await;
    let source = handoff::start(&harness, "remember:handoff source").await;
    let clients = Transports::new(&harness).await;
    let mut request = handoff::review(&source);
    request.idempotency_key = Some("parity-handoff".into());
    let args = serde_json::to_value(&request).unwrap();
    let created = success(&clients.remote, "task_handoff", &args).await;
    let replay = success(&clients.http, "task_handoff", &args).await;
    assert_dispatch_identity(&created, &replay);
    assert_ne!(replay["session_id"], source.session_id);
    assert_eq!(replay["handoff"]["source_task_id"], source.id);
    assert_eq!(replay["permission_context"]["source"], "handoff_default");
    let summary = created["handoff"]["summary_task_id"].as_str().unwrap();
    assert_eq!(replay["handoff"]["summary_task_id"], summary);
    assert_ne!(summary, id(&created));
    assert_eq!(
        harness
            .client
            .tasks_by_kind(TaskKind::ContextSummary)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(harness.client.tasks().await.unwrap().len(), 2);
    std::fs::write(
        harness.workspace.join(format!("fixture-release-{summary}")),
        "",
    )
    .unwrap();
    let finished = harness.finished(id(&created)).await;
    assert_eq!(finished.state, TaskState::Succeeded);
    let replay = success(&clients.http, "task_handoff", &args).await;
    assert_eq!(replay["handoff"]["summary_task_id"], summary);
    assert_eq!(
        replay["provider_session_id"],
        json!(finished.provider_session_id)
    );
    assert_eq!(replay["dispatch_created"], false);
    clients.close().await;
    harness.close().await;
}

async fn assert_error_parity(clients: &Transports, tool: &'static str, args: &Value, code: &str) {
    let (http, remote) = tokio::join!(
        call(&clients.http, tool, args),
        call(&clients.remote, tool, args)
    );
    assert_eq!(http.is_error, Some(true), "{http:?}");
    assert_eq!(remote.is_error, http.is_error, "{remote:?}");
    let http = http.structured_content.unwrap();
    let remote = remote.structured_content.unwrap();
    assert_eq!(http["code"], code, "{http:?}");
    assert_eq!(remote["code"], http["code"], "{remote:?}");
}

#[tokio::test]
async fn cross_transport_conflicts_and_invalid_requests_match() {
    let harness = Harness::new().await;
    let clients = Transports::new(&harness).await;
    let args = json!({"cli_id":"codex","cwd":harness.workspace,"prompt":"initial","idempotency_key":"parity-conflict"});
    let first = success(&clients.http, "task_start", &args).await;
    assert_eq!(
        harness.finished(id(&first)).await.state,
        TaskState::Succeeded
    );
    let mut changed = args.clone();
    changed["permission"] = "read_only".into();
    assert_error_parity(&clients, "task_start", &changed, "idempotency_conflict").await;
    changed["prompt"] = "  ".into();
    assert_error_parity(&clients, "task_start", &changed, "invalid_request").await;
    assert_error_parity(
        &clients,
        "task_start",
        &json!({"cwd":harness.workspace,"prompt":"missing target"}),
        "invalid_request",
    )
    .await;
    assert_error_parity(
        &clients,
        "task_resume",
        &json!({"task_id":"missing","prompt":"continue"}),
        "task_not_found",
    )
    .await;
    assert_error_parity(
        &clients,
        "task_handoff",
        &json!({"source_task_id":"missing","cli_id":"codex","prompt":"review"}),
        "task_not_found",
    )
    .await;
    assert_eq!(harness.client.tasks().await.unwrap().len(), 1);
    clients.close().await;
    harness.close().await;
}

#[tokio::test]
async fn cross_transport_results_preserve_pagination_and_validation() {
    let harness = Harness::new().await;
    let clients = Transports::new(&harness).await;
    let schema =
        json!({"type":"object","required":["answer"],"properties":{"answer":{"type":"string"}}});
    for (prompt, validation, incomplete) in [
        ("schema-long", OutputValidation::Valid, false),
        ("schema-truncated", OutputValidation::Truncated, true),
        (
            "schema-wrong-type",
            OutputValidation::Invalid {
                path: "/answer".into(),
                reason: "type".into(),
            },
            false,
        ),
    ] {
        let mut request = harness.request(prompt);
        request.output_schema = Some(schema.clone());
        let task = harness.client.start(&request).await.unwrap();
        let finished = harness.finished(&task.id).await;
        assert_eq!(finished.state, TaskState::Succeeded);
        let mut offset = 0;
        let mut pages = String::new();
        loop {
            let args = json!({"task_id":task.id, "offset":offset, "limit":65536, "response_mode":"compact"});
            let (http, remote) = tokio::join!(
                success(&clients.http, "task_result", &args),
                success(&clients.remote, "task_result", &args),
            );
            assert_eq!(http, remote);
            assert_eq!(http["id"], task.id);
            assert_eq!(http["session_id"], task.session_id);
            assert_eq!(http["validation"], json!(validation));
            assert_eq!(http["output_offset"], offset);
            assert_eq!(
                http["output_total_bytes"],
                json!(finished.output_total_bytes)
            );
            assert_eq!(http["output_incomplete"], incomplete);
            let output = http["output"].as_str().unwrap();
            pages.push_str(output);
            let Some(next) = http["output_next_offset"].as_u64() else {
                break;
            };
            assert_eq!(next, offset + output.len() as u64);
            assert!(next > offset);
            offset = next;
        }
        assert_eq!(pages.len() as u64, finished.output_total_bytes.unwrap());
        if prompt == "schema-long" {
            assert!(offset > 0);
        }
        let full = json!({"task_id":task.id,"offset":0,"limit":128});
        let (http, remote) = tokio::join!(
            success(&clients.http, "task_result", &full),
            success(&clients.remote, "task_result", &full),
        );
        assert_eq!(http, remote);
        assert_eq!(
            http["provider_session_id"],
            json!(finished.provider_session_id)
        );
    }
    clients.close().await;
    harness.close().await;
}
