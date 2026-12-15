use super::*;
use axum::{Json, Router, http::StatusCode, routing::post};
use tokio::{net::TcpListener, sync::Notify, task::JoinHandle, time};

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
    assert_eq!(client.agents().await.unwrap_err().code, "service_error");
    server.abort();

    let app = Router::new().route(
        "/api/v1/agents/login",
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
    let received = Arc::new(Notify::new());
    let app = Router::new().route(
        "/api/v1/tasks/fixture/wait",
        post({
            let received = received.clone();
            move |Json(request): Json<WaitTaskRequest>| async move {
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
    let wait = client.wait(&request);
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
    server.abort();
}
