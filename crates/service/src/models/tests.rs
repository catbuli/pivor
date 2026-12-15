use super::*;
use std::{os::unix::fs::PermissionsExt, path::Path};

fn fixture(directory: &Path, name: &str) -> String {
    let path = directory.join(name);
    std::fs::write(&path, "#!/bin/sh\ncd -- \"$(dirname -- \"$0\")\"\nwhile IFS= read -r line; do\ncase \"$line\" in\n*'\"method\":\"initialize\"'*) printf '%s\\n' '{\"id\":1,\"result\":{}}' ;;\n*'\"method\":\"model/list\"'*) cat response.json ;;\n*'\"method\":\"config/read\"'*) printf '%s\\n' '{\"id\":3,\"result\":{\"config\":{}}}' ;;\nesac\ndone\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    path.to_string_lossy().into_owned()
}

fn response(directory: &Path, name: &str) {
    std::fs::write(directory.join("response.json"), serde_json::json!({"id":2,"result":{"data":[{"model":name,"supportedReasoningEfforts":[{"reasoningEffort":"custom-level"}]}],"nextCursor":null}}).to_string() + "\n").unwrap();
}

#[tokio::test]
async fn cache_is_scoped_to_cli_and_failed_refresh_preserves_previous_catalog() {
    let directory = tempfile::tempdir().unwrap();
    let environment = ExecutableEnvironment::from_paths([
        Path::new("/usr/bin").to_path_buf(),
        Path::new("/bin").to_path_buf(),
    ]);
    let first = fixture(directory.path(), "first");
    let second = fixture(directory.path(), "second");
    let discovery = ModelDiscovery::default();
    response(directory.path(), "model-one");
    let catalog = discovery
        .query(CliId::Codex, &first, &environment, false)
        .await
        .unwrap();
    assert_eq!(catalog.models[0].id, "model-one");
    assert_eq!(catalog.reasoning_efforts, ["custom-level"]);
    response(directory.path(), "model-two");
    assert_eq!(
        discovery
            .query(CliId::Codex, &first, &environment, false)
            .await
            .unwrap()
            .models[0]
            .id,
        "model-one"
    );
    assert_eq!(
        discovery
            .query(CliId::Codex, &second, &environment, false)
            .await
            .unwrap()
            .models[0]
            .id,
        "model-two"
    );
    assert_eq!(
        discovery
            .query(CliId::Codex, &first, &environment, true)
            .await
            .unwrap()
            .models[0]
            .id,
        "model-two"
    );
    std::fs::write(
        directory.path().join("response.json"),
        "{\"id\":2,\"error\":{\"message\":\"login expired\"}}\n",
    )
    .unwrap();
    let error = discovery
        .query(CliId::Codex, &first, &environment, true)
        .await
        .unwrap_err();
    assert_eq!(error.code, "model_query_failed");
    assert_eq!(
        discovery
            .query(CliId::Codex, &first, &environment, false)
            .await
            .unwrap()
            .models[0]
            .id,
        "model-two"
    );
    std::fs::write(&first, "#!/bin/sh\nexit 1\n").unwrap();
    assert!(
        discovery
            .query(CliId::Codex, &first, &environment, false)
            .await
            .is_err()
    );
    assert_eq!(
        discovery
            .cached_efforts(CliId::Codex, &first, &environment)
            .await,
        Vec::<String>::new()
    );
}

#[tokio::test]
async fn cancelled_query_terminates_descendant_processes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("blocked-cli");
    std::fs::write(&path, "#!/bin/sh\ncd -- \"$(dirname -- \"$0\")\"\n(while :; do printf x >> alive; sleep 0.02; done) &\nwait\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let environment = ExecutableEnvironment::from_paths([
        Path::new("/usr/bin").to_path_buf(),
        Path::new("/bin").to_path_buf(),
    ]);
    let discovery = ModelDiscovery::default();
    let query = tokio::spawn(async move {
        discovery
            .query(CliId::Codex, path.to_str().unwrap(), &environment, false)
            .await
    });
    let alive = directory.path().join("alive");
    tokio::time::timeout(Duration::from_secs(5), async {
        while !alive.exists() {
            assert!(!query.is_finished());
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    query.abort();
    assert!(query.await.unwrap_err().is_cancelled());
    let size = alive.metadata().unwrap().len();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(size, alive.metadata().unwrap().len());
}

#[tokio::test]
async fn persisted_cache_survives_restart_and_respects_refresh_and_binary_changes() {
    let directory = tempfile::tempdir().unwrap();
    let cache_path = directory.path().join("model-catalog-cache.json");
    let environment = ExecutableEnvironment::from_paths([
        Path::new("/usr/bin").to_path_buf(),
        Path::new("/bin").to_path_buf(),
    ]);
    let executable = fixture(directory.path(), "codex-fixture");
    response(directory.path(), "model-persisted");
    let first = ModelDiscovery::with_cache_path(cache_path.clone());
    let catalog = first
        .query(CliId::Codex, &executable, &environment, false)
        .await
        .unwrap();
    assert_eq!(catalog.models[0].id, "model-persisted");

    response(directory.path(), "model-updated");
    let restarted = ModelDiscovery::with_cache_path(cache_path.clone());
    assert_eq!(
        restarted
            .cached_efforts(CliId::Codex, &executable, &environment)
            .await,
        ["custom-level"]
    );
    assert_eq!(
        restarted
            .query(CliId::Codex, &executable, &environment, false)
            .await
            .unwrap()
            .models[0]
            .id,
        "model-persisted"
    );
    assert_eq!(
        restarted
            .query(CliId::Codex, &executable, &environment, true)
            .await
            .unwrap()
            .models[0]
            .id,
        "model-updated"
    );

    let after_refresh = ModelDiscovery::with_cache_path(cache_path);
    assert_eq!(
        after_refresh
            .query(CliId::Codex, &executable, &environment, false)
            .await
            .unwrap()
            .models[0]
            .id,
        "model-updated"
    );

    std::fs::write(&executable, "#!/bin/sh\nexit 1\n").unwrap();
    assert!(
        after_refresh
            .query(CliId::Codex, &executable, &environment, false)
            .await
            .is_err()
    );
}
