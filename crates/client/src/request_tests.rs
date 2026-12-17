use super::*;
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{RawQuery, Request},
    http::{StatusCode, Uri, header},
    routing::{get, post},
};
use tokio::{
    net::TcpListener,
    sync::{Notify, mpsc},
    task::JoinHandle,
    time,
};

async fn serve(app: Router) -> (tempfile::TempDir, ServiceClient, JoinHandle<()>) {
    let data = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let discovery = Discovery {
        endpoint: format!("http://{}", listener.local_addr().unwrap()),
        token: "fixture".into(),
        mcp_token: "fixture-mcp".into(),
        instance_id: "fixture".into(),
        pid: 1,
        api_version: SERVICE_COMPAT_VERSION,
    };
    tokio::fs::write(
        data.path().join("runtime.json"),
        serde_json::to_vec(&discovery).unwrap(),
    )
    .await
    .unwrap();
    let client = ServiceClient::new(data.path(), discovery).unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (data, client, server)
}

#[test]
fn api_urls_use_one_prefix_for_both_loopback_origins() {
    for origin in ["http://127.0.0.1:1234", "http://[::1]:1234"] {
        for endpoint in [origin.to_owned(), format!("{origin}/")] {
            for (route, path) in [
                (routes::HEALTH, "/api/v1/health"),
                (routes::TASKS_STREAM, "/api/v1/tasks/stream"),
                (routes::LOGS_STREAM, "/api/v1/logs/stream"),
            ] {
                let url = api_url(&endpoint, route).unwrap();
                assert_eq!(url.as_str(), format!("{origin}{path}"));
            }
        }
    }
    let invalid = api_url("invalid", routes::HEALTH).unwrap_err();
    assert_eq!(invalid.code, "invalid_discovery");
    assert_eq!(invalid.message, "Invalid service address");
    let cannot_join = api_url("mailto:fixture", routes::HEALTH).unwrap_err();
    assert_eq!(cannot_join.code, "service_unavailable");
    assert_eq!(cannot_join.message, service_unavailable().message);
}

#[tokio::test]
async fn event_streams_use_the_management_paths() {
    let events = |request: Request| async move {
        assert_eq!(request.headers()[header::AUTHORIZATION], "Bearer fixture");
        assert_eq!(request.headers()[header::ACCEPT], "text/event-stream");
        ([(header::CONTENT_TYPE, "text/event-stream")], "")
    };
    let app = Router::new()
        .route("/api/v1/tasks/stream", get(events))
        .route("/api/v1/logs/stream", get(events));
    let (_data, client, server) = serve(app).await;
    let mut connected = 0;
    client
        .watch_task_events(|| connected += 1, |_| panic!("unexpected event"))
        .await
        .unwrap();
    client
        .watch_service_logs(|| connected += 1, |_| panic!("unexpected event"))
        .await
        .unwrap();
    assert_eq!(connected, 2);
    server.abort();
}

#[tokio::test]
async fn query_requests_preserve_the_wire_format() {
    let (sender, mut received) = mpsc::unbounded_channel();
    let app = Router::new().fallback(move |uri: Uri| async move {
        sender.send(uri).unwrap();
        (
            StatusCode::BAD_REQUEST,
            Json(ApiError::new("captured", "Request captured")),
        )
    });
    let (_data, client, server) = serve(app).await;
    let kind = TaskKind::ContextSummary;
    let special = "中文 +&?#%";
    let list = ListSessionsRequest {
        cwd: Some("/tmp/fixture".into()),
        cli_id: Some(CliId::Codex),
        agent_id: Some(AgentId("fixture".into())),
        query: Some(special.into()),
        cursor: Some("next".into()),
        limit: Some(0),
        page: Some(0),
    };
    let detail = GetSessionRequest {
        session_id: "abc-123".into(),
        cursor: Some(special.into()),
        limit: Some(0),
    };
    let task_query = TaskQuery {
        after_sequence: Some(0),
        offset: Some(0),
        limit: Some(0),
    };
    let errors = [
        client.connections().await.unwrap_err(),
        client.current_connections().await.unwrap_err(),
        client.tasks().await.unwrap_err(),
        client.active_tasks().await.unwrap_err(),
        client.tasks_by_kind(kind).await.unwrap_err(),
        client
            .get_query::<(), _>(routes::TASKS, &routes::TaskListQuery::default())
            .await
            .unwrap_err(),
        client
            .get_query::<(), _>(routes::CONNECTIONS, &routes::ConnectionsQuery::default())
            .await
            .unwrap_err(),
        client
            .task_view("fixture", &TaskQuery::default())
            .await
            .unwrap_err(),
        client.sessions_by_kind(&list, kind).await.unwrap_err(),
        client.session_by_kind(&detail, kind).await.unwrap_err(),
        client
            .task_view_with_kind("fixture", &task_query, Some(kind))
            .await
            .unwrap_err(),
    ];
    for (error, (expected, decoded_field)) in errors.into_iter().zip([
        ("/api/v1/connections", None),
        ("/api/v1/connections?refresh=false", None),
        ("/api/v1/tasks", None),
        ("/api/v1/tasks?active=true", None),
        ("/api/v1/tasks?kind=context_summary", None),
        ("/api/v1/tasks", None),
        ("/api/v1/connections", None),
        ("/api/v1/tasks/fixture", None),
        (
            "/api/v1/sessions?kind=context_summary&cwd=%2Ftmp%2Ffixture&cli_id=codex&agent_id=fixture&query=%E4%B8%AD%E6%96%87+%2B%26%3F%23%25&cursor=next&limit=0&page=0",
            Some("query"),
        ),
        (
            "/api/v1/sessions/abc-123?kind=context_summary&cursor=%E4%B8%AD%E6%96%87+%2B%26%3F%23%25&limit=0",
            Some("cursor"),
        ),
        (
            "/api/v1/tasks/fixture?kind=context_summary&after_sequence=0&offset=0&limit=0",
            None,
        ),
    ]) {
        assert_eq!(error.code, "captured");
        let uri = received.try_recv().unwrap();
        assert_eq!(uri.to_string(), expected);
        if let Some(field) = decoded_field {
            let url = reqwest::Url::parse(&format!("http://127.0.0.1{uri}")).unwrap();
            let value = url.query_pairs().find(|(key, _)| key == field).unwrap().1;
            assert_eq!(value, special);
        }
    }
    server.abort();
}

#[test]
fn dynamic_templates_accept_existing_id_formats() {
    for id in ["abc-123", "fixture", "00112233-4455-4677-8899-aabbccddeeff"] {
        for (route, suffix) in [
            (routes::TASK, ""),
            (routes::TASK_DIFF, "/diff"),
            (routes::TASK_CANCEL, "/cancel"),
            (routes::TASK_APPROVAL, "/approval"),
            (routes::TASK_WAIT, "/wait"),
            (routes::TASK_RESUME, "/resume"),
            (routes::TASK_HANDOFF, "/handoff"),
        ] {
            assert_eq!(
                task_path(route, id).unwrap(),
                format!("/tasks/{id}{suffix}")
            );
        }
        for (route, suffix) in [
            (routes::SESSION, ""),
            (routes::SESSION_WORKTREE, "/worktree"),
            (routes::SESSION_WORKTREE_CLEANUP, "/worktree/cleanup"),
        ] {
            assert_eq!(
                session_path(route, id).unwrap(),
                format!("/sessions/{id}{suffix}")
            );
        }
    }
}

#[tokio::test]
async fn invalid_ids_are_rejected_before_discovery() {
    let (data, client, server) = serve(Router::new()).await;
    tokio::fs::remove_file(data.path().join("runtime.json"))
        .await
        .unwrap();
    for id in [
        "", ".", "..", "a/b", "a?b", "a#b", "a&b", "a%2Fb", "a_b", "中文",
    ] {
        assert_eq!(client.task(id).await.unwrap_err().code, "invalid_task_id");
        assert_eq!(
            client.session_worktree(id).await.unwrap_err().code,
            "invalid_session_id"
        );
    }
    server.abort();
}

#[tokio::test]
async fn task_cancel_has_no_request_body_with_or_without_kind() {
    let (sender, mut received) = mpsc::unbounded_channel();
    let app = Router::new().route(
        "/api/v1/tasks/fixture/cancel",
        post(move |request: Request| async move {
            assert!(!request.headers().contains_key(header::CONTENT_TYPE));
            let query = request.uri().query().map(str::to_owned);
            assert!(
                to_bytes(request.into_body(), 1024)
                    .await
                    .unwrap()
                    .is_empty()
            );
            sender.send(query).unwrap();
            (
                StatusCode::BAD_REQUEST,
                Json(ApiError::new("captured", "Request captured")),
            )
        }),
    );
    let (_data, client, server) = serve(app).await;
    for (kind, query) in [
        (None, None),
        (Some(TaskKind::Standard), Some("kind=standard")),
    ] {
        assert_eq!(
            client
                .cancel_with_kind("fixture", kind)
                .await
                .unwrap_err()
                .code,
            "captured"
        );
        assert_eq!(received.try_recv().unwrap().as_deref(), query);
    }
    server.abort();
}

#[tokio::test]
async fn missing_cli_login_route_is_distinct_from_other_service_errors() {
    let request = CliLoginRequest {
        cli_id: CliId::Zcode,
        provider: Some("bigmodel".into()),
        resolved_path: "fixture".into(),
    };
    let (_data, client, server) = serve(Router::new()).await;
    assert_eq!(
        client.cli_login(&request).await.unwrap_err().code,
        "cli_login_route_unavailable"
    );
    assert_eq!(client.clis().await.unwrap_err().code, "service_error");
    server.abort();

    let app = Router::new().route(
        "/api/v1/clis/login",
        post(|| async {
            (
                StatusCode::NOT_FOUND,
                Json(ApiError::new("cli_login_unavailable", "CLI unavailable")),
            )
        }),
    );
    let (_data, client, server) = serve(app).await;
    assert_eq!(
        client.cli_login(&request).await.unwrap_err().code,
        "cli_login_unavailable"
    );
    server.abort();
}

#[tokio::test]
async fn task_wait_uses_a_seventy_second_http_timeout() {
    for (kind, expected_query) in [
        (None, None),
        (Some(TaskKind::ContextSummary), Some("kind=context_summary")),
    ] {
        let received = Arc::new(Notify::new());
        let app = Router::new().route(
            "/api/v1/tasks/fixture/wait",
            post({
                let received = received.clone();
                move |RawQuery(query): RawQuery, Json(request): Json<WaitTaskRequest>| async move {
                    assert_eq!(query.as_deref(), expected_query);
                    assert_eq!(request.task_id, "fixture");
                    assert_eq!(request.timeout_secs, Some(50));
                    received.notify_one();
                    std::future::pending::<Json<TaskRecord>>().await
                }
            }),
        );
        let (_data, client, server) = serve(app).await;
        let request = WaitTaskRequest {
            task_id: "fixture".into(),
            timeout_secs: Some(50),
        };
        let wait = client.wait_with_kind(&request, kind);
        tokio::pin!(wait);
        tokio::select! {
            () = received.notified() => {},
            result = &mut wait => panic!("wait finished before the server received it: {result:?}"),
        }

        time::pause();
        time::advance(Duration::from_secs(69)).await;
        assert!(futures_util::poll!(&mut wait).is_pending());
        let error = time::timeout(Duration::from_secs(2), wait)
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(error.code, "service_unavailable");
        time::resume();
        server.abort();
    }
}
