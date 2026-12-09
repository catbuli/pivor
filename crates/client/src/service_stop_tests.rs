use super::*;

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
            instance_id: "replacement".into(),
            pid: 1,
            api_version: API_VERSION,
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
