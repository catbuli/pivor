use super::*;

#[test]
fn only_matching_application_and_api_versions_are_reused() {
    let mut health: Health = serde_json::from_value(serde_json::json!({
        "api_version": SERVICE_COMPAT_VERSION,
        "instance_id": "old",
        "active_tasks": 0,
        "data_dir": "fixture",
        "version": "0.0.1",
    }))
    .unwrap();
    assert_eq!(health.origin, ServiceOrigin::Unknown);
    for origin in [
        ServiceOrigin::Unknown,
        ServiceOrigin::Cli,
        ServiceOrigin::Desktop,
    ] {
        health.origin = origin;
        for active in [0, 1] {
            health.active_tasks = active;
            health.api_version = SERVICE_COMPAT_VERSION;
            for version in ["0.0.1", "999.0.0", "unknown"] {
                health.version = version.into();
                assert!(!same_version(&health));
            }
            health.version = env!("CARGO_PKG_VERSION").into();
            assert!(same_version(&health));
            health.api_version = PREVIOUS_SERVICE_COMPAT_VERSION;
            assert!(!same_version(&health));
        }
    }
}

#[tokio::test]
async fn switching_either_origin_requires_the_reviewed_instance_and_tasks() {
    use axum::{
        Json, Router,
        http::StatusCode,
        routing::{get, post},
    };
    for (origin, version, api_version) in [
        (ServiceOrigin::Cli, "999.0.0", SERVICE_COMPAT_VERSION),
        (ServiceOrigin::Desktop, "0.0.1", SERVICE_COMPAT_VERSION),
        (ServiceOrigin::Desktop, env!("CARGO_PKG_VERSION"), 4),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let _session = desktop_session(data).unwrap();
        let runtime = data.join("runtime.json");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let discovery = serde_json::json!({"api_version": api_version,"instance_id":"previous","pid":1,"token":"fixture","endpoint": format!("http://{}", listener.local_addr().unwrap())});
        tokio::fs::write(&runtime, discovery.to_string())
            .await
            .unwrap();
        let health = serde_json::json!({
            "origin":origin,"api_version":api_version,"version":version,
            "instance_id":"previous","active_tasks":1,"data_dir": data
        });
        let status = serde_json::json!({"health":health,"recent_tasks":[{"id":"ongoing","session_id":"session","cli_id":"codex","state":"waiting_input","updated_at":"now","prompt_preview":"preview"}]});
        let file = runtime.clone();
        let app = Router::new()
            .route("/api/v1/health", get(move || async move { Json(health) }))
            .route("/api/v1/service", get(move || async move { Json(status) }))
            .route(
                "/api/v1/service/stop",
                post(move |Json(request): Json<StopServiceRequest>| async move {
                    assert_eq!(request.instance_id, "previous");
                    if request.active_task_ids != ["ongoing"] {
                        return Err((
                            StatusCode::CONFLICT,
                            Json(ApiError::new("service_tasks_changed", "Review again")),
                        ));
                    }
                    tokio::fs::remove_file(file).await.unwrap();
                    Ok(Json(serde_json::json!({"stopping":true})))
                }),
            );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let ServiceStart::VersionMismatch(review) =
            start_desktop_service(data, Path::new("must-not-spawn"))
                .await
                .unwrap()
        else {
            panic!("expected version confirmation")
        };
        assert_eq!(review.health.origin, origin);
        assert_eq!(review.health.version, version);
        assert_eq!(
            ServiceClient::for_desktop(data).await.err().unwrap().code,
            if api_version == SERVICE_COMPAT_VERSION {
                "service_version_mismatch"
            } else {
                "incompatible_service"
            }
        );
        assert_eq!(
            ServiceClient::discover(data).await.is_ok(),
            api_version == SERVICE_COMPAT_VERSION,
        );
        if api_version == PREVIOUS_SERVICE_COMPAT_VERSION {
            assert_eq!(
                stop_running_service(data, true).await.unwrap_err().code,
                "active_tasks_running",
            );
        }
        stop_desktop_service_for_update(data, true).await.unwrap();
        let mut request = StopServiceRequest {
            instance_id: "unrelated".into(),
            active_task_ids: Vec::new(),
        };
        assert_eq!(
            stop_for_switch(data, &request).await.unwrap_err().code,
            "instance_mismatch"
        );
        request.instance_id = review.health.instance_id;
        assert_eq!(
            stop_for_switch(data, &request).await.unwrap_err().code,
            "service_tasks_changed"
        );
        assert!(runtime.exists());
        request
            .active_task_ids
            .push(review.recent_tasks[0].id.clone());
        stop_for_switch(data, &request).await.unwrap();
        assert!(!runtime.exists());
        server.abort();
    }
}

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
                    origin: ServiceOrigin::Unknown,
                    mcp_command: None,
                    api_version: 4,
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
        (2, "old-instance", "incompatible_service"),
        (3, "old-instance", "incompatible_service"),
        (4, "other", "instance_mismatch"),
        (4, "old-instance", "active_tasks_running"),
    ] {
        let old = serde_json::json!({"api_version":version,"instance_id":instance,"pid":1,"token":"fixture","endpoint":endpoint});
        tokio::fs::write(&runtime, old.to_string()).await.unwrap();
        if code == "incompatible_service" {
            assert_eq!(
                inspect_service_start(dir.path()).await.unwrap_err().code,
                code
            );
            let request = StopServiceRequest {
                instance_id: instance.into(),
                active_task_ids: Vec::new(),
            };
            assert_eq!(
                stop_for_switch(dir.path(), &request)
                    .await
                    .unwrap_err()
                    .code,
                code
            );
        }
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
    stop_desktop_service_for_update(dir.path(), true)
        .await
        .unwrap();
    assert!(runtime.exists());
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
