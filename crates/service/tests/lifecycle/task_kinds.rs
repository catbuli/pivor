use super::{
    handoff::{handoff, review, start},
    *,
};
use pivor_service::mcp::{Backend, PivorMcp};
use rmcp::model::CallToolResult;

async fn tool(
    client: &RunningService<RoleClient, ()>,
    name: &'static str,
    args: Value,
) -> CallToolResult {
    client
        .call_tool(
            CallToolRequestParams::new(name).with_arguments(args.as_object().unwrap().clone()),
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn management_and_mcp_keep_summary_tasks_in_separate_views() {
    let h = Harness::new().await;
    let source = start(&h, "business request").await;
    assert_eq!(source.kind, TaskKind::Standard);
    assert_eq!(source.state, TaskState::Succeeded);
    let mut summary = TaskRecord {
        id: uuid::Uuid::new_v4().to_string(),
        kind: TaskKind::ContextSummary,
        summary_origin: Some(ContextSummaryOrigin {
            source_task_id: source.id.clone(),
            target_task_id: "target-task".into(),
        }),
        prompt: "internal summary prompt".into(),
        output: "internal summary output".into(),
        state: TaskState::Failed,
        ..source.clone()
    };
    let mixed_summary_id = summary.id.clone();
    {
        let mut db = rusqlite::Connection::open(h.dir.path().join("data/pivor.sqlite3")).unwrap();
        db.busy_timeout(Duration::from_secs(5)).unwrap();
        let tx = db.transaction().unwrap();
        tx.execute(
            "UPDATE tasks SET data = json_remove(data, '$.kind') WHERE id = ?1",
            [&source.id],
        )
        .unwrap();
        for hidden in [false, true] {
            if hidden {
                summary.id = uuid::Uuid::new_v4().to_string();
                summary.session_id = summary.id.clone();
            }
            tx.execute(
                "INSERT INTO tasks (id, request, data) VALUES (?1, '{}', ?2)",
                [&summary.id, &serde_json::to_string(&summary).unwrap()],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }
    assert_eq!(h.client.tasks().await.unwrap()[0].id, source.id);
    assert_eq!(
        h.client
            .tasks_by_kind(TaskKind::ContextSummary)
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        h.client.task(&summary.id).await.unwrap().summary_origin,
        summary.summary_origin
    );
    assert_eq!(
        h.client.service_status().await.unwrap().recent_tasks.len(),
        1
    );
    let session_query = ListSessionsRequest {
        limit: Some(1),
        page: None,
        ..Default::default()
    };
    let summaries = h
        .client
        .sessions_by_kind(&session_query, TaskKind::ContextSummary)
        .await
        .unwrap();
    assert_eq!(summaries.sessions[0].id, summary.session_id);
    assert!(summaries.next_cursor.is_some());
    let detail_query = GetSessionRequest {
        session_id: source.session_id.clone(),
        cursor: None,
        limit: Some(1),
    };
    let detail = h
        .client
        .session_by_kind(&detail_query, TaskKind::ContextSummary)
        .await
        .unwrap();
    assert_eq!(detail.session.task_count, 1);
    assert_eq!(detail.tasks[0].id, mixed_summary_id);

    let local = h.mcp().await;
    let (bridge_io, client_io) = tokio::io::duplex(4096);
    let bridge = PivorMcp::new(Backend::Remote(h.client.clone()));
    let (bridge, remote) = tokio::join!(bridge.serve(bridge_io), ().serve(client_io));
    let bridge = bridge.unwrap();
    let remote = remote.unwrap();
    for client in [&local, &remote] {
        let list = tool(
            client,
            "session_list",
            json!({"limit": 1, "kind": "context_summary"}),
        )
        .await;
        let list: SessionList = serde_json::from_value(list.structured_content.unwrap()).unwrap();
        assert_eq!(list.sessions[0].latest_task_id, source.id);
        assert!(list.next_cursor.is_none());
        let detail = tool(
            client,
            "session_get",
            json!({"session_id": source.session_id, "limit": 1}),
        )
        .await;
        let detail: SessionDetail =
            serde_json::from_value(detail.structured_content.unwrap()).unwrap();
        assert_eq!(detail.session.task_count, 1);
        assert_eq!(detail.tasks[0].id, source.id);
        let hidden = tool(
            client,
            "session_get",
            json!({"session_id": summary.session_id}),
        )
        .await;
        assert_eq!(
            hidden.structured_content.unwrap()["code"],
            "session_not_found"
        );

        let page = tool(
            client,
            "task_result",
            json!({"task_id": source.id, "limit": 1}),
        )
        .await;
        assert_eq!(page.structured_content.unwrap()["kind"], "standard");
        for (name, args) in [
            (
                "task_status",
                json!({"task_id": mixed_summary_id, "after_sequence": 0}),
            ),
            (
                "task_result",
                json!({"task_id": mixed_summary_id, "limit": 1}),
            ),
            (
                "task_wait",
                json!({"task_id": mixed_summary_id, "timeout_secs": 1, "response_mode": "compact"}),
            ),
            ("task_cancel", json!({"task_id": mixed_summary_id})),
            (
                "task_resume",
                json!({"task_id": mixed_summary_id, "prompt": "resume"}),
            ),
            (
                "task_handoff",
                json!({"source_task_id": mixed_summary_id, "cli_id": "claude", "prompt": "handoff"}),
            ),
        ] {
            let rejected = tool(client, name, args).await;
            assert_eq!(rejected.is_error, Some(true), "{name}");
            assert_eq!(
                rejected.structured_content.unwrap()["code"],
                "unsupported_task_kind",
                "{name}"
            );
        }
        let with_progress = serde_json::from_value(json!({
            "name": "task_wait",
            "arguments": {"task_id": mixed_summary_id, "timeout_secs": 1},
            "_meta": {"progressToken": "summary-wait"}
        }))
        .unwrap();
        let rejected = client.call_tool(with_progress).await.unwrap();
        assert_eq!(
            rejected.structured_content.unwrap()["code"],
            "unsupported_task_kind"
        );
    }
    remote.cancel().await.unwrap();
    bridge.cancel().await.unwrap();
    local.cancel().await.unwrap();

    let resumed = h
        .client
        .resume(&h.continuation(&source.id, "business continuation"))
        .await
        .unwrap();
    let resumed = h.finished(&resumed.id).await;
    assert_eq!(resumed.state, TaskState::Succeeded);
    let mut request = review(&resumed);
    request.history_scope = Some(HandoffHistoryScope::Session);
    request.include_prompt = Some(true);
    request.include_output = Some(true);
    handoff(&h, &request).await;
    let input = fixture_arguments(&h.workspace).join("\n");
    assert!(input.contains(&source.prompt));
    assert!(input.contains(&resumed.prompt));
    assert!(!input.contains(&summary.prompt));
    assert!(!input.contains(&summary.output));

    let mut request = h.request("sleep");
    request.timeout_secs = Some(60);
    let active = h.client.start(&request).await.unwrap();
    for (path, expected) in [
        ("/tasks?active=true&kind=standard", vec![active.id]),
        ("/tasks?active=true&kind=context_summary", vec![]),
        (
            "/tasks?active=false&kind=context_summary&ignored=1",
            vec![mixed_summary_id, summary.id],
        ),
    ] {
        let tasks: Vec<TaskRecord> = h
            .client
            .request::<_, ()>(reqwest::Method::GET, path, None)
            .await
            .unwrap();
        let mut ids: Vec<_> = tasks.into_iter().map(|task| task.id).collect();
        ids.sort();
        let mut expected = expected;
        expected.sort();
        assert_eq!(ids, expected, "{path}");
    }
    h.close().await;
}

#[tokio::test]
async fn management_query_rejections_preserve_http_status_and_body() {
    let h = Harness::new().await;
    let discovery: Discovery =
        serde_json::from_slice(&std::fs::read(h.dir.path().join("data/runtime.json")).unwrap())
            .unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    for path in [
        "/api/v1/tasks?active=invalid",
        "/api/v1/tasks?kind=unknown",
        "/api/v1/tasks/fixture?limit=invalid",
        "/api/v1/sessions?kind=unknown",
        "/api/v1/sessions/fixture?limit=invalid",
    ] {
        let response = http
            .get(format!("{}{path}", discovery.endpoint))
            .bearer_auth(&discovery.token)
            .send()
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            reqwest::StatusCode::BAD_REQUEST,
            "{path}"
        );
        let error: ApiError = response.json().await.unwrap();
        assert_eq!(error.code, "invalid_request", "{path}");
        assert_eq!(
            error.message, "Invalid query format or field types",
            "{path}"
        );
    }
    let response = http
        .get(format!(
            "{}/api/v1/connections?refresh=invalid",
            discovery.endpoint
        ))
        .bearer_auth(&discovery.token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::BAD_REQUEST);
    assert_eq!(
        response.headers()["content-type"],
        "text/plain; charset=utf-8"
    );
    assert!(
        response
            .text()
            .await
            .unwrap()
            .starts_with("Failed to deserialize query string")
    );
    h.close().await;
}

#[tokio::test]
async fn external_dispatch_rejects_system_task_metadata() {
    let h = Harness::new().await;
    let client = h.mcp().await;
    let start = serde_json::to_value(h.request("dispatch")).unwrap();
    for (path, name, args) in [
        ("/tasks", "task_start", start),
        (
            "/tasks/missing/resume",
            "task_resume",
            json!({"task_id": "missing", "prompt": "resume"}),
        ),
        (
            "/tasks/missing/handoff",
            "task_handoff",
            json!({"source_task_id": "missing", "cli_id": "claude", "prompt": "handoff"}),
        ),
    ] {
        for (field, value) in [
            ("kind", json!("context_summary")),
            (
                "summary_origin",
                json!({"source_task_id": "source", "target_task_id": "target"}),
            ),
            ("summary_task_id", json!("summary")),
            ("summary_status", json!("summarized")),
            ("summary_reason", json!("disabled")),
            ("queue_wait_reason", json!("context_summary")),
            ("handoff", json!({"summary_task_id": "summary"})),
        ] {
            let mut body = args.clone();
            body[field] = value;
            let http_error = h
                .client
                .request::<TaskRecord, _>(reqwest::Method::POST, path, Some(&body))
                .await
                .unwrap_err();
            assert_eq!(http_error.code, "invalid_request", "{name} {field}");
            let mcp_error = tool(&client, name, body).await;
            assert_eq!(mcp_error.is_error, Some(true));
            assert!(
                mcp_error
                    .content
                    .iter()
                    .any(|item| { item.as_text().is_some_and(|text| text.text.contains(field)) }),
                "{name} {field}: {mcp_error:?}"
            );
        }
    }
    assert!(h.client.tasks().await.unwrap().is_empty());
    client.cancel().await.unwrap();
    h.close().await;
}
