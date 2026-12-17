use super::*;
use crate::AppState;
use axum::{
    ServiceExt,
    body::{Body, to_bytes},
    extract::Request,
    http::StatusCode,
    response::Response,
};
use futures_util::StreamExt;
use pivor_core::ServiceLogLevel::{Error, Info, Warn};
use std::{convert::Infallible, fs, path::Path};

fn open(dir: &Path) -> ServiceLog {
    let mut log = ServiceLog::new(dir.to_path_buf());
    log.stderr = false;
    log
}

async fn call(
    mut router: impl ServiceExt<Request, Response = Response, Error = Infallible>,
    request: Request,
) -> Response {
    router.call(request).await.unwrap()
}

#[tokio::test]
async fn concurrent_start_is_logged_without_a_startup_error() {
    let dir = tempfile::tempdir().unwrap();
    let lock = fs::File::create(dir.path().join("service.lock")).unwrap();
    fs2::FileExt::lock_exclusive(&lock).unwrap();
    let error = crate::serve(dir.path().into()).await.unwrap_err();
    assert_eq!(error.code, "already_running");
    let log = fs::read_to_string(app_log::path(dir.path())).unwrap();
    assert!(
        log.contains("[service/lifecycle] A service is already running for this data directory")
    );
    assert!(!log.contains("Startup failed"));
    assert!(!dir.path().join("runtime.json").exists());
}

#[tokio::test]
async fn startup_database_failure_is_written_to_application_log() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("pivor.sqlite3")).unwrap();
    let error = crate::serve(dir.path().into()).await.unwrap_err();
    assert_eq!(error.code, "storage_error");
    let log = fs::read_to_string(app_log::path(dir.path())).unwrap();
    assert!(
            log.contains(
                " ERROR [service/lifecycle] Startup failed | Could not open the task database | storage_error"
            )
        );
}

#[tokio::test]
async fn log_stream_requires_auth_and_pushes_only_new_entries() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pivor.sqlite3");
    let store = crate::storage::Store::open(&path).await.unwrap();
    let log = Arc::new(open(dir.path()));
    let stop = tokio_util::sync::CancellationToken::new();
    let state = AppState {
        manager: crate::TaskManager::new(
            store,
            dir.path().into(),
            log.clone(),
            pivor_core::ServiceOrigin::Cli,
        ),
        discovery: Arc::new(pivor_core::Discovery {
            endpoint: "http://127.0.0.1:0".into(),
            token: "service-log-test-bearer".into(),
            mcp_token: "mcp-test-bearer".into(),
            instance_id: "fixture".into(),
            pid: std::process::id(),
            api_version: pivor_core::SERVICE_COMPAT_VERSION,
        }),
        data_dir: dir.path().into(),
        stop: stop.clone(),
        log: log.clone(),
        started_at: crate::now(),
    };
    let router = crate::router(state);
    let request = |path, authenticated, origin| {
        let mut request = Request::builder().uri(path);
        if authenticated {
            request = request.header("Authorization", "Bearer service-log-test-bearer");
        }
        if origin {
            request = request.header("Origin", "http://localhost");
        }
        request.body(Body::empty()).unwrap()
    };
    let stream_path = "/api/v1/logs/stream";
    assert_eq!(
        call(router.clone(), request(stream_path, false, false))
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(router.clone(), request(stream_path, true, true))
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let rejected = Request::builder()
        .uri("/api/v1/tasks/private-route-id?secret=private-query")
        .header("Authorization", "Bearer private-wrong-token")
        .body(Body::from("private-http-body"))
        .unwrap();
    assert_eq!(
        call(router.clone(), rejected).await.status(),
        StatusCode::UNAUTHORIZED
    );
    let invalid_query = request(
        "/api/v1/tasks/private-route-id?limit=private-invalid-limit",
        true,
        false,
    );
    assert_eq!(
        call(router.clone(), invalid_query).await.status(),
        StatusCode::BAD_REQUEST
    );
    let invalid_settings = pivor_core::Settings {
        max_concurrent_tasks: 0,
        ..Default::default()
    };
    let request_with_body = Request::builder()
        .method("PUT")
        .uri("/api/v1/settings")
        .header("Authorization", "Bearer service-log-test-bearer")
        .header("Content-Type", "application/json")
        .body(Body::from(
            serde_json::to_string(&invalid_settings).unwrap(),
        ))
        .unwrap();
    assert_eq!(
        call(router.clone(), request_with_body).await.status(),
        StatusCode::BAD_REQUEST
    );
    log.record(
        Info,
        "service/lifecycle",
        "Background service started",
        None,
    );
    log.record(Warn, "service/ipc", "IPC write warning", None);
    let stream = call(router.clone(), request(stream_path, true, false)).await;
    assert_eq!(stream.status(), StatusCode::OK);
    assert_eq!(stream.headers()["content-type"], "text/event-stream");
    let mut body = stream.into_body().into_data_stream();
    let storage_secret = "service-log-private-database-field";
    rusqlite::Connection::open(path)
        .unwrap()
        .execute(
            "INSERT INTO settings (id,data) VALUES (1,?1)",
            [serde_json::json!({ "clis": storage_secret }).to_string()],
        )
        .unwrap();
    let response = call(router, request("/api/v1/settings", true, false)).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let response = to_bytes(response.into_body(), 8192).await.unwrap();
    let response = serde_json::from_slice::<pivor_core::ApiError>(&response).unwrap();
    assert_eq!(response.code, "storage_error");
    assert!(!response.message.contains(storage_secret));
    for target in ["service/storage", "service/http"] {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(2), body.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let json = frame
            .strip_prefix(b"data: ")
            .unwrap()
            .strip_suffix(b"\n\n")
            .unwrap();
        let entry = serde_json::from_slice::<ServiceLogEntry>(json).unwrap();
        assert_eq!(entry.level, Error);
        assert_eq!(entry.target, target);
        assert!(!entry.detail.unwrap().contains(storage_secret));
    }
    stop.cancel();
    assert!(body.next().await.is_none());
    let contents = fs::read_to_string(app_log::path(&log.data_dir)).unwrap();
    assert!(contents.contains(
            " WARN  [service/http] HTTP authentication failed | GET /api/v1/tasks/{id} 401 | unauthorized"
        ));
    assert!(contents.contains(
        " WARN  [service/http] HTTP request did not complete | GET /api/v1/tasks/{id} 400 | invalid_request"
    ));
    assert!(contents.contains(
        " ERROR [service/http] HTTP request failed | GET /api/v1/settings 500 | storage_error"
    ));
    assert!(contents.contains(
        " WARN  [service/settings] Service settings validation failed | invalid_settings"
    ));
    assert!(contents.contains(
            " WARN  [service/http] HTTP request did not complete | PUT /api/v1/settings 400 | invalid_settings"
        ));
    for secret in [
        storage_secret,
        "service-log-test-bearer",
        "private-wrong-token",
        "private-route-id",
        "private-query",
        "private-invalid-limit",
        "private-http-body",
    ] {
        assert!(!contents.contains(secret));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn executed_task_content_stays_in_task_storage() {
    use pivor_core::{CliId, Settings, StartTaskRequest, TaskState};
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    fs::create_dir(data.join("logs")).unwrap();
    let executable = data.join("mock-codex");
    fs::write(&executable, r#"#!/bin/sh
if [ "$1" = "--version" ]; then
    printf '%s\n' "codex fixture"
    exit
fi
printf '%s\n' '{"type":"thread.started","thread_id":"fixture"}'
printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"private-task-output-fixture"}}'
printf '%s\n' '{"type":"turn.failed","error":{"message":"private-task-event-fixture"}}'
printf '%s\n' "private-task-stderr-fixture" >&2
exit 1
"#).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    let store = crate::storage::Store::open(&data.join("pivor.sqlite3"))
        .await
        .unwrap();
    let log = Arc::new(open(data));
    let manager = crate::TaskManager::new(
        store,
        data.into(),
        log.clone(),
        pivor_core::ServiceOrigin::Cli,
    );
    let mut settings = Settings::default();
    settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Codex)
        .unwrap()
        .executable = executable.to_string_lossy().into();
    manager
        .with_service_log(manager.save_settings(settings))
        .await
        .unwrap();
    let prompt = "private-task-prompt-fixture";
    let task = manager
        .with_service_log(manager.start(StartTaskRequest {
            cli_id: Some(CliId::Codex),
            agent_id: None,
            cwd: data.to_string_lossy().into(),
            worktree: None,
            prompt: prompt.into(),
            files: None,
            output_schema: None,
            timeout_secs: Some(10),
            idempotency_key: None,
            model: None,
            reasoning_effort: None,
            permission: None,
            caller: None,
        }))
        .await
        .unwrap();
    let task = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let record = manager.wait(&task.id, 1, None).await.unwrap();
            if record.state.is_terminal() {
                return record;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(task.state, TaskState::Failed);
    assert_eq!(task.prompt, prompt);
    assert_eq!(task.output, "private-task-output-fixture");
    let raw_log = fs::read_to_string(data.join("logs").join(format!("{}.jsonl", task.id))).unwrap();
    let service_log = fs::read_to_string(app_log::path(data)).unwrap();
    assert!(service_log.contains("Service settings saved"));
    assert!(service_log.contains("[service/task] Task queued"));
    assert!(service_log.contains("[service/task] Task started"));
    assert!(service_log.contains(&format!(
        "Task finished | task_id={} | cli_id=Codex | state=Failed | exit_code=1",
        task.id
    )));
    assert!(!service_log.contains(prompt));
    for text in [
        "private-task-output-fixture",
        "private-task-event-fixture",
        "private-task-stderr-fixture",
    ] {
        assert!(raw_log.contains(text));
        assert!(!service_log.contains(text));
    }
    manager.shutdown().await;
}
