use axum::{
    ServiceExt,
    body::{Body, to_bytes},
    extract::Request,
    response::Response,
};
use pivor_core::{
    CliId, Discovery, ResumeTaskRequest, SERVICE_COMPAT_VERSION, Settings, StartTaskRequest,
    TaskKind, TaskState,
};
use serde_json::{Value, json};
use std::{convert::Infallible, os::unix::fs::PermissionsExt, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

async fn call(
    mut router: impl ServiceExt<Request, Response = Response, Error = Infallible>,
    request: Request,
) -> Response {
    router.call(request).await.unwrap()
}

fn rpc_messages(body: &str) -> Vec<Value> {
    if body.starts_with('{') {
        return vec![serde_json::from_str(body).unwrap()];
    }
    body.lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .filter(|data| !data.trim().is_empty())
        .map(|data| serde_json::from_str(data).unwrap())
        .collect()
}

#[tokio::test]
async fn http_mcp_delivers_opt_in_progress_and_lists_collaboration_prompts() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir(data_dir.join("logs")).unwrap();
    std::fs::write(data_dir.join("notes.txt"), "notes").unwrap();
    let fake_codex = data_dir.join("codex");
    std::fs::write(&fake_codex, r#"#!/bin/sh
case "$*" in
    --version) printf '%s\n' 'fixture'; exit ;;
    --help) printf '%s\n' '  --json-schema <schema>' '  --effort <level> (low, medium, high, xhigh, max)'; exit ;;
    'exec --help'|'exec resume --help') printf '%s\n' '  --output-schema <PATH>'; exit ;;
esac
if [ "$1" = "-p" ]; then
    while [ "$#" -gt 0 ] && [ "$1" != "--" ]; do
        if [ "$1" = "--json-schema" ]; then
            printf '%s' "$2" > claude-schema.json
            shift
        fi
        shift
    done
    printf '%s\n' '{"type":"assistant","session_id":"http-claude","message":{"content":[{"type":"text","text":"checking"},{"type":"tool_use","id":"claude-step","name":"Read"}]}}'
    printf '%s\n' '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"claude-step","is_error":false}]}}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"http-claude","result":"ready","structured_output":{"answer":"ready"}}'
    exit
fi
resume=0
while [ "$#" -gt 0 ] && [ "$1" != "--" ]; do
    if [ "$1" = "resume" ]; then
        resume=1
    fi
    if [ "$1" = "--output-schema" ]; then
        printf '%s' "$2" > schema-path.txt
        cp "$2" captured-schema.json
        shift
    fi
    shift
done
shift
if [ "$resume" = "1" ]; then
    shift
fi
printf '%s' "$1" > received-prompt.txt
printf '%s\n' '{"type":"thread.started","thread_id":"http-fixture"}'
sleep 0.5
printf '%s\n' '{"type":"item.started","item":{"id":"http-step","type":"command_execution","command":"fixture check"}}'
sleep 0.6
printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"ready"}}'
printf '%s\n' '{"type":"turn.completed"}'
"#).unwrap();
    std::fs::set_permissions(&fake_codex, std::fs::Permissions::from_mode(0o700)).unwrap();
    let store = crate::storage::Store::open(&data_dir.join("pivor.sqlite3"))
        .await
        .unwrap();
    let log = Arc::new(crate::service_log::ServiceLog::new(data_dir.clone()));
    let manager = crate::TaskManager::new(
        store.clone(),
        data_dir.clone(),
        log.clone(),
        pivor_core::ServiceOrigin::Cli,
    );
    let mut settings = Settings::default();
    for cli in &mut settings.clis {
        cli.executable = fake_codex.to_string_lossy().into_owned();
    }
    manager.save_settings(settings).await.unwrap();
    let stop = CancellationToken::new();
    let state = crate::AppState {
        manager: manager.clone(),
        discovery: Arc::new(Discovery {
            endpoint: "http://127.0.0.1:0".into(),
            token: "management-test-token".into(),
            mcp_token: "http-test-token".into(),
            instance_id: "fixture".into(),
            pid: std::process::id(),
            api_version: SERVICE_COMPAT_VERSION,
        }),
        data_dir: data_dir.clone(),
        stop: stop.clone(),
        connection_lock: Arc::default(),
        store: store.clone(),
        log,
        started_at: crate::now(),
    };
    let router = crate::router(state);
    let post = async |session: Option<&axum::http::HeaderValue>, message: Value| {
        let mut request = Request::builder()
            .method("POST")
            .uri("/mcp")
            .header("Host", "127.0.0.1")
            .header("Authorization", "Bearer http-test-token")
            .header("Accept", "application/json, text/event-stream")
            .header("Content-Type", "application/json");
        if let Some(session) = session {
            request = request
                .header("mcp-session-id", session)
                .header("mcp-protocol-version", "2025-03-26");
        }
        call(
            router.clone(),
            request.body(Body::from(message.to_string())).unwrap(),
        )
        .await
    };
    let read = async |response: axum::response::Response| {
        assert_eq!(response.status(), 200);
        let bytes = tokio::time::timeout(
            Duration::from_secs(8),
            to_bytes(response.into_body(), 256 * 1024),
        )
        .await
        .unwrap()
        .unwrap();
        let response = std::str::from_utf8(&bytes).unwrap();
        let messages = rpc_messages(response);
        assert!(!messages.is_empty(), "{response}");
        messages
    };
    let initialized = post(None, json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"wire-test","version":"1"}
    }})).await;
    let session = initialized.headers()["mcp-session-id"].clone();
    let init = read(initialized).await;
    assert!(init[0]["result"]["capabilities"]["prompts"].is_object());
    assert!(store.connection_history().await.unwrap().is_empty());
    let early = read(
        post(
            Some(&session),
            json!({"jsonrpc":"2.0","id":0,"method":"tools/list","params":{}}),
        )
        .await,
    )
    .await;
    assert!(early[0]["result"]["tools"].is_array());
    assert!(early[0]["result"].get("cacheScope").is_none());
    assert!(store.connection_history().await.unwrap().is_empty());
    assert_eq!(
        post(
            Some(&session),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"})
        )
        .await
        .status(),
        202
    );
    let ids = std::sync::atomic::AtomicU32::new(2);
    let rpc = async |method, params| {
        let id = ids.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        read(
            post(
                Some(&session),
                json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}),
            )
            .await,
        )
        .await
    };
    let listed = rpc("prompts/list", json!({})).await;
    let prompts = listed[0]["result"]["prompts"].as_array().unwrap();
    assert_eq!(prompts.len(), 3);
    for (name, required, optional) in [
        ("code-review", "target", "focus"),
        ("second-opinion", "topic", "context"),
        ("bug-triage", "symptom", "scope"),
    ] {
        let entry = prompts
            .iter()
            .find(|prompt| prompt["name"] == name)
            .unwrap();
        assert_eq!(entry["arguments"][0]["name"], required);
        assert_eq!(entry["arguments"][0]["required"], true);
        assert_eq!(entry["arguments"][1]["name"], optional);
        assert_eq!(entry["arguments"][1]["required"], false);
        let result = rpc(
            "prompts/get",
            json!({"name":name, "arguments":{(required):"test-target", (optional):"test-context"}}),
        )
        .await;
        let message = &result[0]["result"]["messages"][0];
        assert_eq!(message["role"], "user");
        let text = message["content"]["text"].as_str().unwrap();
        for expected in [
            "cli_list",
            "agent_list",
            "agent_id",
            "task_start",
            "task_handoff",
            "read_only",
            "files",
            "test-target",
            "test-context",
        ] {
            assert!(text.contains(expected));
        }
    }
    for params in [
        json!({"name":"other"}),
        json!({"name":"code-review","arguments":{"focus":"API"}}),
        json!({"name":"second-opinion","arguments":{"topic":" "}}),
        json!({"name":"bug-triage","arguments":{"symptom":false}}),
    ] {
        let error = rpc("prompts/get", params).await;
        assert_eq!(error[0]["error"]["code"], -32602);
    }
    assert!(manager.tasks(TaskKind::Standard).await.unwrap().is_empty());
    let history = store.connection_history().await.unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].event.client_name, "wire-test");
    assert_eq!(history[0].event.transport, "http");
    let listed = rpc("tools/call", json!({"name":"cli_list","arguments":{}})).await;
    let listed = &listed.last().unwrap()["result"];
    assert_eq!(listed["isError"], false, "{listed}");
    let clis: Vec<pivor_core::CliStatus> =
        serde_json::from_str(listed["content"][0]["text"].as_str().unwrap()).unwrap();
    let deepseek = clis
        .iter()
        .find(|cli| cli.config.id == CliId::Deepseek)
        .unwrap();
    let capabilities = &deepseek.capabilities;
    assert!(capabilities.model_override);
    assert!(capabilities.reasoning_override);
    assert!(capabilities.cancellation);
    assert!(capabilities.resume);
    assert!(!capabilities.output_schema);
    assert!(capabilities.interactive_approval);
    assert!(!deepseek.config.interactive_approval);
    let bare_model = rpc(
        "tools/call",
        json!({"name":"cli_models","arguments":{"cli_id":"deepseek","model":"deepseek-flash"}}),
    )
    .await;
    let error = &bare_model.last().unwrap()["result"];
    assert_eq!(error["isError"], true);
    assert_eq!(error["structuredContent"]["code"], "invalid_request");
    assert!(
        error["structuredContent"]["message"]
            .as_str()
            .unwrap()
            .contains("provider/model")
    );

    let schema = json!({"type":"object"});
    let task_request: StartTaskRequest = serde_json::from_value(json!({
        "cli_id":"codex","cwd":data_dir,"prompt":"Review the notes","files":["./notes.txt"],"output_schema":schema
    })).unwrap();
    for cli_id in [CliId::Zcode, CliId::Deepseek, CliId::Hermes] {
        let unsupported = StartTaskRequest {
            cli_id: Some(cli_id),
            ..task_request.clone()
        };
        assert_eq!(
            manager.start(unsupported).await.unwrap_err().code,
            "unsupported_capability"
        );
    }

    for with_token in [true, false] {
        let task = manager.start(task_request.clone()).await.unwrap();
        assert_eq!(task.prompt, "Review the notes");
        assert_eq!(task.files, Some(vec!["notes.txt".into()]));
        let mut params =
            json!({"name":"task_wait","arguments":{"task_id":task.id,"timeout_secs":5}});
        if with_token {
            params["_meta"] = json!({"progressToken":"http-test"});
            params["arguments"]["response_mode"] = "compact".into();
        }
        let messages = rpc("tools/call", params).await;
        assert_eq!(
            messages.last().unwrap()["result"]["structuredContent"]["state"],
            "succeeded"
        );
        let notifications = &messages[..messages.len() - 1];
        if with_token {
            let result = &messages.last().unwrap()["result"];
            assert_eq!(result["structuredContent"]["next"], "task_result");
            assert!(result["structuredContent"].get("output").is_none());
            assert!(result.to_string().len() < 2048);
            assert!(notifications.len() >= 2, "{messages:?}");
            for (index, notification) in notifications.iter().enumerate() {
                assert_eq!(notification["method"], "notifications/progress");
                assert_eq!(notification["params"]["progressToken"], "http-test");
                assert_eq!(
                    notification["params"]["progress"].as_f64(),
                    Some((index + 1) as f64)
                );
                assert!(notification["params"].get("total").is_none());
            }
            assert!(
                notifications.iter().any(|event| {
                    event["params"]["message"]
                        .as_str()
                        .unwrap()
                        .contains("fixture check")
                }),
                "{messages:?}"
            );
            assert_eq!(
                notifications.last().unwrap()["params"]["message"],
                "Completed"
            );
        } else {
            assert!(notifications.is_empty(), "{messages:?}");
        }
    }
    let sent = std::fs::read_to_string(data_dir.join("received-prompt.txt")).unwrap();
    assert!(sent.contains(r#""notes.txt""#));
    assert!(sent.ends_with("Review the notes"));
    let captured: Value =
        serde_json::from_slice(&std::fs::read(data_dir.join("captured-schema.json")).unwrap())
            .unwrap();
    assert_eq!(captured, schema);
    let schema_path = std::fs::read_to_string(data_dir.join("schema-path.txt")).unwrap();
    assert!(!std::path::Path::new(&schema_path).exists());
    let previous = manager.tasks(TaskKind::Standard).await.unwrap().remove(0);
    let resume: ResumeTaskRequest = serde_json::from_value(json!({
        "task_id":previous.id,"prompt":"Review the notes again","files":["notes.txt"],"output_schema":schema
    })).unwrap();
    let resumed = manager.resume(resume).await.unwrap();
    assert_eq!(
        manager.wait(&resumed.id, 5, None).await.unwrap().state,
        TaskState::Succeeded
    );
    assert_eq!(resumed.provider_session_id, previous.provider_session_id);
    let sent = std::fs::read_to_string(data_dir.join("received-prompt.txt")).unwrap();
    assert!(sent.ends_with("Review the notes again"));
    let schema_path = std::fs::read_to_string(data_dir.join("schema-path.txt")).unwrap();
    assert!(!std::path::Path::new(&schema_path).exists());
    let settings = Settings {
        max_concurrent_tasks: 1,
        ..manager.settings().await.unwrap()
    };
    manager.save_settings(settings).await.unwrap();
    let running = manager.start(task_request.clone()).await.unwrap();
    let queued = manager.start(task_request).await.unwrap();
    let messages = rpc(
        "tools/call",
        json!({
            "name":"task_wait",
            "_meta":{"progressToken":"queued-test"},
            "arguments":{"task_id":queued.id,"timeout_secs":0}
        }),
    )
    .await;
    assert_eq!(messages[0]["params"]["message"], "Queued (position 1)");
    assert_eq!(
        messages[1]["result"]["structuredContent"]["state"],
        "queued"
    );
    manager.cancel(&queued.id, None).await.unwrap();
    manager.cancel(&running.id, None).await.unwrap();
    let catalog = rpc(
        "tools/call",
        json!({"name":"cli_models","arguments":{"cli_id":"claude"}}),
    )
    .await;
    let catalog = &catalog.last().unwrap()["result"]["structuredContent"];
    assert_eq!(catalog["cli_id"], "claude");
    assert_eq!(catalog["model_list_supported"], false);
    assert_eq!(
        catalog["reasoning_efforts"],
        json!(["low", "medium", "high", "xhigh", "max"])
    );
    let request: StartTaskRequest = serde_json::from_value(json!({
        "cli_id":"claude","cwd":data_dir,"prompt":"Review the notes","model":"sonnet","reasoning_effort":"high","output_schema":schema,"idempotency_key":"http-claude-start"
    })).unwrap();
    let started = manager.start(request).await.unwrap();
    let task_id = started.id.as_str();
    assert_eq!(started.cli_id, CliId::Claude);
    manager.wait(task_id, 5, None).await.unwrap();
    let result = rpc(
        "tools/call",
        json!({"name":"task_result","arguments":{"task_id":task_id}}),
    )
    .await;
    let result = &result.last().unwrap()["result"]["structuredContent"];
    assert_eq!(result["state"], "succeeded");
    assert_eq!(result["provider_session_id"], "http-claude");
    assert_eq!(
        serde_json::from_str::<Value>(result["output"].as_str().unwrap()).unwrap(),
        json!({"answer":"ready"})
    );
    assert!(
        result["events"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|event| event["steps"].as_array().unwrap())
            .any(|step| step["id"] == "claude-step" && step["state"] == "completed")
    );
    let captured: Value =
        serde_json::from_slice(&std::fs::read(data_dir.join("claude-schema.json")).unwrap())
            .unwrap();
    assert_eq!(captured, schema);
    let resume: ResumeTaskRequest = serde_json::from_value(
        json!({"task_id":task_id,"prompt":"Continue","output_schema":schema}),
    )
    .unwrap();
    let resumed = manager.resume(resume).await.unwrap();
    let next = manager.wait(&resumed.id, 5, None).await.unwrap();
    assert_eq!(next.state, TaskState::Succeeded);
    assert_eq!(next.provider_session_id.as_deref(), Some("http-claude"));
    assert_eq!(next.parent_task_id.as_deref(), Some(task_id));
    let arguments = json!({
        "source_task_id":next.id,"cli_id":"codex","prompt":"Independent review",
        "include_prompt":true,"idempotency_key":"http-handoff"
    });
    let mismatched = call(
        router.clone(),
        Request::builder()
            .method("POST")
            .uri(format!("/api/v1/tasks/{task_id}/handoff"))
            .header("Host", "127.0.0.1")
            .header("Authorization", "Bearer management-test-token")
            .header("Content-Type", "application/json")
            .body(Body::from(arguments.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(mismatched.status(), 400);
    let response = rpc(
        "tools/call",
        json!({"name":"task_handoff","arguments":arguments}),
    )
    .await;
    let handoff = &response.last().unwrap()["result"]["structuredContent"];
    assert_eq!(handoff["handoff"]["source_task_id"], next.id);
    assert_eq!(handoff["handoff"]["source_session_id"], task_id);
    assert_eq!(handoff["handoff"]["source_cli_id"], "claude");
    assert_eq!(handoff["caller"], "wire-test");
    assert_eq!(handoff["permission"], "read_only");
    assert_eq!(handoff["session_id"], handoff["id"]);
    assert_ne!(handoff["session_id"], next.session_id);
    assert!(handoff["parent_task_id"].is_null());
    let mut compact = arguments.clone();
    compact["response_mode"] = "compact".into();
    let replay = rpc(
        "tools/call",
        json!({"name":"task_handoff","arguments":compact}),
    )
    .await;
    let receipt = &replay.last().unwrap()["result"]["structuredContent"];
    assert_eq!(receipt["id"], handoff["id"]);
    assert_eq!(receipt["source_task_id"], next.id);
    assert_eq!(receipt["permission_source"], "handoff_default");
    assert!(receipt.get("prompt").is_none());
    let reviewed = manager
        .wait(handoff["id"].as_str().unwrap(), 5, None)
        .await
        .unwrap();
    assert_eq!(reviewed.state, TaskState::Succeeded);
    assert_eq!(
        reviewed.provider_session_id.as_deref(),
        Some("http-fixture")
    );
    let sent = std::fs::read_to_string(data_dir.join("received-prompt.txt")).unwrap();
    assert!(sent.contains("Independent review"));
    assert!(sent.contains("Continue"));
    assert!(!sent.contains("http-claude"));
    stop.cancel();
    manager.shutdown().await;
}
