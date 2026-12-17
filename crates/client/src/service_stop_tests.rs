use super::*;
use axum::{
    Json, Router,
    extract::RawQuery,
    http::StatusCode,
    routing::{get, post},
};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU32, Ordering};

fn active_task(id: &str, kind: TaskKind) -> Value {
    json!({
        "id": id,
        "kind": kind,
        "session_id": id,
        "cli_id": "codex",
        "state": "running",
        "cwd": ".",
        "created_at": "now",
        "updated_at": "now",
        "prompt": "Task prompt",
        "output": "",
        "output_truncated": false,
        "events": []
    })
}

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
        let mut tasks = vec![active_task("ongoing", TaskKind::Standard)];
        let mut expected = vec!["ongoing"];
        if api_version == SERVICE_COMPAT_VERSION {
            tasks.push(active_task("summary", TaskKind::ContextSummary));
            expected.push("summary");
        } else {
            tasks[0].as_object_mut().unwrap().remove("kind");
        }
        let health = serde_json::json!({
            "origin":origin,"api_version":api_version,"version":version,
            "instance_id":"previous","active_tasks":tasks.len(),"data_dir": data
        });
        let status = serde_json::json!({"health":health,"recent_tasks":[{"id":"ongoing","session_id":"session","cli_id":"codex","state":"waiting_input","updated_at":"now","prompt_preview":"preview"}]});
        let file = runtime.clone();
        let app = Router::new()
            .route("/api/v1/health", get(move || async move { Json(health) }))
            .route("/api/v1/service", get(move || async move { Json(status) }))
            .route(
                "/api/v1/tasks",
                get(move |RawQuery(query): RawQuery| async move {
                    assert_eq!(query.as_deref(), Some("active=true"));
                    Json(tasks)
                }),
            )
            .route(
                "/api/v1/service/stop",
                post(move |Json(request): Json<StopServiceRequest>| async move {
                    assert_eq!(request.instance_id, "previous");
                    if request.active_task_ids != expected {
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
        assert!(desktop_update_stop_snapshot(data).await.unwrap().is_none());
        stop_desktop_service_for_update(data, None).await.unwrap();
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
        if api_version == SERVICE_COMPAT_VERSION {
            assert_eq!(review.recent_tasks[1].kind, TaskKind::ContextSummary);
            request.active_task_ids = vec!["ongoing".into()];
            assert_eq!(
                stop_for_switch(data, &request).await.unwrap_err().code,
                "service_tasks_changed"
            );
        }
        request.active_task_ids = review
            .recent_tasks
            .into_iter()
            .map(|task| task.id)
            .collect();
        stop_for_switch(data, &request).await.unwrap();
        assert!(!runtime.exists());
        server.abort();
    }
}

#[tokio::test]
async fn desktop_update_stops_only_the_reviewed_instance_and_task_set() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let runtime = data.join("runtime.json");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut discovery = Discovery {
        endpoint: format!("http://{}", listener.local_addr().unwrap()),
        token: "fixture".into(),
        mcp_token: String::new(),
        instance_id: "original".into(),
        pid: 1,
        api_version: SERVICE_COMPAT_VERSION,
    };
    let health_file = runtime.clone();
    let stopped_file = runtime.clone();
    let data_dir = data.to_string_lossy().into_owned();
    let active = Arc::new(AtomicU32::new(1));
    let task_reads = Arc::new(AtomicU32::new(0));
    let stop_requests = Arc::new(AtomicU32::new(0));
    let app = Router::new()
        .route(
            "/api/v1/health",
            get(move || async move {
                let discovery: Discovery =
                    serde_json::from_slice(&tokio::fs::read(health_file).await.unwrap()).unwrap();
                Json(json!({
                    "origin": "desktop",
                    "instance_id": discovery.instance_id,
                    "version": env!("CARGO_PKG_VERSION"),
                    "api_version": SERVICE_COMPAT_VERSION,
                    "active_tasks": 1,
                    "data_dir": data_dir,
                }))
            }),
        )
        .route(
            "/api/v1/tasks",
            get({
                let active = active.clone();
                let task_reads = task_reads.clone();
                move |RawQuery(query): RawQuery| async move {
                    assert_eq!(query.as_deref(), Some("active=true"));
                    task_reads.fetch_add(1, Ordering::Relaxed);
                    let mut tasks = vec![active_task("a", TaskKind::Standard)];
                    if active.load(Ordering::Relaxed) == 2 {
                        tasks.push(active_task("b", TaskKind::ContextSummary));
                    }
                    Json(tasks)
                }
            }),
        )
        .route(
            "/api/v1/service/stop",
            post({
                let stop_requests = stop_requests.clone();
                move |Json(request): Json<StopServiceRequest>| async move {
                    stop_requests.fetch_add(1, Ordering::Relaxed);
                    if request.active_task_ids != ["a", "b"] {
                        return Err((
                            StatusCode::CONFLICT,
                            Json(ApiError::new("service_tasks_changed", "Review again")),
                        ));
                    }
                    assert_eq!(request.instance_id, "replacement");
                    tokio::fs::remove_file(stopped_file).await.unwrap();
                    Ok(Json(json!({"stopping": true})))
                }
            }),
        );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    assert!(desktop_update_stop_snapshot(data).await.unwrap().is_none());
    tokio::fs::write(&runtime, serde_json::to_vec(&discovery).unwrap())
        .await
        .unwrap();
    assert_eq!(
        stop_desktop_service_for_update(data, None)
            .await
            .unwrap_err()
            .code,
        "instance_mismatch"
    );
    let original = desktop_update_stop_snapshot(data).await.unwrap().unwrap();
    let request = StopServiceRequest {
        instance_id: original.instance_id,
        active_task_ids: original
            .active_tasks
            .into_iter()
            .map(|task| task.id)
            .collect(),
    };
    assert_eq!(request.active_task_ids, ["a"]);
    active.store(2, Ordering::Relaxed);
    assert_eq!(
        stop_desktop_service_for_update(data, Some(&request))
            .await
            .unwrap_err()
            .code,
        "service_tasks_changed"
    );
    assert_eq!(task_reads.load(Ordering::Relaxed), 1);
    discovery.instance_id = "replacement".into();
    tokio::fs::write(&runtime, serde_json::to_vec(&discovery).unwrap())
        .await
        .unwrap();
    assert_eq!(
        stop_desktop_service_for_update(data, Some(&request))
            .await
            .unwrap_err()
            .code,
        "instance_mismatch"
    );
    assert_eq!(stop_requests.load(Ordering::Relaxed), 1);
    let reviewed = desktop_update_stop_snapshot(data).await.unwrap().unwrap();
    let request = StopServiceRequest {
        instance_id: reviewed.instance_id,
        active_task_ids: reviewed
            .active_tasks
            .into_iter()
            .map(|task| task.id)
            .collect(),
    };
    stop_desktop_service_for_update(data, Some(&request))
        .await
        .unwrap();
    assert!(!runtime.exists());
    assert_eq!(task_reads.load(Ordering::Relaxed), 2);
    server.abort();
}

#[tokio::test]
async fn upgrade_stops_only_a_verified_idle_previous_service() {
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
    stop_desktop_service_for_update(dir.path(), None)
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
