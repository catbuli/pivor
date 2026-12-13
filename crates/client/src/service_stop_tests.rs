use super::*;

#[tokio::test]
async fn upgrade_stops_only_a_verified_idle_previous_service() {
    use axum::{
        Json, Router,
        routing::{get, post},
    };
    use std::sync::atomic::{AtomicU32, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let runtime = dir.path().join("runtime.json");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let active = Arc::new(AtomicU32::new(1));
    let count = active.clone();
    let file = runtime.clone();
    let data_dir = dir.path().to_string_lossy().into_owned();
    let app = Router::new()
        .route(
            "/api/v1/health",
            get(move || async move {
                Json(Health {
                    api_version: 2,
                    version: "old".into(),
                    instance_id: "old-instance".into(),
                    active_tasks: count.load(Ordering::Relaxed),
                    data_dir,
                    started_at: None,
                })
            }),
        )
        .route(
            "/api/v1/service/stop",
            post(move |Json(request): Json<StopServiceRequest>| async move {
                assert_eq!(request.instance_id, "old-instance");
                assert!(request.active_task_ids.is_empty());
                tokio::fs::remove_file(file).await.unwrap();
                Json(serde_json::json!({"stopping":true}))
            }),
        );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    for (version, instance, code) in [
        (
            SERVICE_COMPAT_VERSION + 1,
            "old-instance",
            "incompatible_service",
        ),
        (2, "other", "instance_mismatch"),
        (2, "old-instance", "active_tasks_running"),
    ] {
        let old = serde_json::json!({"api_version":version,"instance_id":instance,"pid":1,"token":"fixture","endpoint":endpoint});
        tokio::fs::write(&runtime, old.to_string()).await.unwrap();
        assert_eq!(
            stop_running_service(dir.path(), true)
                .await
                .unwrap_err()
                .code,
            code
        );
        assert!(runtime.exists());
    }
    active.store(0, Ordering::Relaxed);
    assert!(ServiceClient::discover(dir.path()).await.is_err());
    stop_running_service(dir.path(), false).await.unwrap();
    assert!(!runtime.exists());
    server.abort();
}

#[tokio::test]
async fn accepts_clean_shutdown_and_rejects_unknown_service_state() {
    let directory = tempfile::tempdir().unwrap();
    wait_for_service_stop(directory.path(), "original")
        .await
        .unwrap();
    let runtime = directory.path().join("runtime.json");
    tokio::fs::write(&runtime, b"invalid").await.unwrap();
    assert_eq!(
        wait_for_service_stop(directory.path(), "original")
            .await
            .unwrap_err()
            .code,
        "invalid_discovery"
    );
    tokio::fs::write(
        &runtime,
        serde_json::to_vec(&Discovery {
            endpoint: "http://127.0.0.1:1".into(),
            token: "fixture".into(),
            mcp_token: "fixture-mcp".into(),
            instance_id: "replacement".into(),
            pid: 1,
            api_version: SERVICE_COMPAT_VERSION,
        })
        .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(
        wait_for_service_stop(directory.path(), "original")
            .await
            .unwrap_err()
            .code,
        "instance_mismatch"
    );
    let path = directory.path().to_path_buf();
    let cleanup = tokio::spawn(async move {
        tokio::task::yield_now().await;
        tokio::fs::remove_file(runtime).await.unwrap();
    });
    wait_for_service_stop(&path, "replacement").await.unwrap();
    cleanup.await.unwrap();
}
