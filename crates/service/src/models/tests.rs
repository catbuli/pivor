use super::*;
use serde_json::Value;
use std::{io, os::unix::fs::PermissionsExt, path::Path};

fn fixture(directory: &Path, name: &str) -> String {
    let path = directory.join(name);
    std::fs::write(&path, "#!/bin/sh\n[ \"$#\" -eq 1 ] && [ \"$1\" = app-server ] || exit 2\ncd -- \"$(dirname -- \"$0\")\"\nwhile IFS= read -r line; do\ncase \"$line\" in\n*'\"method\":\"initialize\"'*) printf '%s\\n' '{\"id\":1,\"result\":{}}' ;;\n*'\"method\":\"model/list\"'*) cat response.json ;;\n*'\"method\":\"config/read\"'*) printf '%s\\n' '{\"id\":3,\"result\":{\"config\":{}}}' ;;\nesac\ndone\n").unwrap();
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
        .query(CliId::Codex, &first, &environment, false, None)
        .await
        .unwrap();
    assert_eq!(catalog.models[0].id, "model-one");
    assert_eq!(catalog.reasoning_efforts, ["custom-level"]);
    response(directory.path(), "model-two");
    assert_eq!(
        discovery
            .query(CliId::Codex, &first, &environment, false, None)
            .await
            .unwrap()
            .models[0]
            .id,
        "model-one"
    );
    assert_eq!(
        discovery
            .query(CliId::Codex, &second, &environment, false, None)
            .await
            .unwrap()
            .models[0]
            .id,
        "model-two"
    );
    assert_eq!(
        discovery
            .query(CliId::Codex, &first, &environment, true, None)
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
        .query(CliId::Codex, &first, &environment, true, None)
        .await
        .unwrap_err();
    assert_eq!(error.code, "model_query_failed");
    assert_eq!(
        discovery
            .query(CliId::Codex, &first, &environment, false, None)
            .await
            .unwrap()
            .models[0]
            .id,
        "model-two"
    );
    std::fs::write(&first, "#!/bin/sh\nexit 1\n").unwrap();
    assert!(
        discovery
            .query(CliId::Codex, &first, &environment, false, None)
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
async fn codex_rejects_a_valid_response_that_crosses_the_query_output_limit() {
    use crate::process::model_query::MAX_QUERY_BYTES;

    let directory = tempfile::tempdir().unwrap();
    let executable = fixture(directory.path(), "codex-fixture");
    let response_file = directory.path().join("response.json");
    let environment =
        ExecutableEnvironment::from_paths([PathBuf::from("/usr/bin"), PathBuf::from("/bin")]);
    let discovery = ModelDiscovery::default();
    response(directory.path(), "at-limit");
    let response = fs::read(&response_file).unwrap();
    let initialize_bytes = b"{\"id\":1,\"result\":{}}\n".len();
    let mut output = vec![b' '; MAX_QUERY_BYTES as usize - initialize_bytes - response.len()];
    output.extend_from_slice(&response);
    fs::write(&response_file, &output).unwrap();
    let catalog = discovery
        .query(CliId::Codex, &executable, &environment, false, None)
        .await
        .unwrap();
    assert_eq!(catalog.models[0].id, "at-limit");

    output.insert(0, b' ');
    fs::write(response_file, output).unwrap();
    let error = discovery
        .query(CliId::Codex, &executable, &environment, true, None)
        .await
        .unwrap_err();
    assert_eq!(error.code, "model_query_failed");
    assert!(error.message.contains("2 MiB limit"));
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
            .query(
                CliId::Codex,
                path.to_str().unwrap(),
                &environment,
                false,
                None,
            )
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
        .query(CliId::Codex, &executable, &environment, false, None)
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
            .query(CliId::Codex, &executable, &environment, false, None)
            .await
            .unwrap()
            .models[0]
            .id,
        "model-persisted"
    );
    assert_eq!(
        restarted
            .query(CliId::Codex, &executable, &environment, true, None)
            .await
            .unwrap()
            .models[0]
            .id,
        "model-updated"
    );

    let after_refresh = ModelDiscovery::with_cache_path(cache_path);
    assert_eq!(
        after_refresh
            .query(CliId::Codex, &executable, &environment, false, None)
            .await
            .unwrap()
            .models[0]
            .id,
        "model-updated"
    );

    std::fs::write(&executable, "#!/bin/sh\nexit 1\n").unwrap();
    assert!(
        after_refresh
            .query(CliId::Codex, &executable, &environment, false, None)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn persisted_cache_written_before_reasoning_efforts_known_still_loads() {
    let directory = tempfile::tempdir().unwrap();
    let cache_path = directory.path().join("model-catalog-cache.json");
    let environment = ExecutableEnvironment::from_paths([
        Path::new("/usr/bin").to_path_buf(),
        Path::new("/bin").to_path_buf(),
    ]);
    let executable = fixture(directory.path(), "codex-fixture");
    response(directory.path(), "model-legacy");
    let first = ModelDiscovery::with_cache_path(cache_path.clone());
    let catalog = first
        .query(CliId::Codex, &executable, &environment, false, None)
        .await
        .unwrap();
    assert_eq!(catalog.models[0].reasoning_efforts_known, None);
    let bytes = std::fs::read(&cache_path).unwrap();
    let mut entries: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(entries.len(), 1);
    for entry in &mut entries {
        let models = entry["catalog"]["models"].as_array_mut().unwrap();
        for model in models {
            let fields = model.as_object_mut().unwrap();
            assert!(fields.remove("reasoning_efforts_known").is_some());
        }
    }
    std::fs::write(&cache_path, serde_json::to_vec(&entries).unwrap()).unwrap();
    let restarted = ModelDiscovery::with_cache_path(cache_path);
    assert_eq!(
        restarted
            .cached_efforts(CliId::Codex, &executable, &environment)
            .await,
        ["custom-level"]
    );
    let catalog = restarted
        .query(CliId::Codex, &executable, &environment, false, None)
        .await
        .unwrap();
    assert_eq!(catalog.models[0].id, "model-legacy");
    assert_eq!(catalog.models[0].reasoning_efforts_known, None);
}

const FIRST_ROUTE: &str = "first/same";
const SECOND_ROUTE: &str = "second%2Fapi/same";
const THIRD_ROUTE: &str = "third/plain";

fn deepseek_fixture(dir: &Path) -> String {
    let executable = dir.join("dsh");
    fs::write(
        &executable,
        r#"#!/bin/sh
root=$(dirname "$0")
if [ "$1" = "--version" ]; then
    printf '%s\n' 'dsh 0.2.2'
    exit
fi
case "$3" in
    --dump-config)
        printf '%s\n' 'runtime diagnostic with secret-fixture-token' >&2
        if [ -f "$root/fail-export" ]; then exit 1; fi
        if [ -f "$root/hang-$2-export" ]; then
            /bin/sleep 60 &
            printf '%s %s\n' "$$" "$!" > "$root/pids"
            pwd -P > "$root/isolation"
            wait
        fi
        cat "$root/$2.yml"
        exit
        ;;
esac
if [ "$2" = "headless" ]; then
    case "$*" in
        *'Summarize the authorized history'*)
            printf '%s\n' "$@" > "$root/summary-args"
            cp "$4" "$root/summary-patch.yml"
            answer='{\"objective\":\"fixture objective\"}'
            ;;
        *long-history*)
            answer=$(printf '%30000s' history | tr ' ' x)
            ;;
        *)
            printf '%s\n' "$@" > "$root/headless-args"
            cp "$4" "$root/runtime-patch.yml"
            answer=done
            ;;
    esac
    session=fixture-native
    case "$*" in *'effort-only fixture'*) session=fixture-effort-only ;; esac
    printf '{"type":"session","sessionId":"%s"}\n' "$session"
    printf '{"type":"final","sessionId":"%s","reason":{"kind":"completed"},"text":"%s"}\n' "$session" "$answer"
    exit
fi
[ "$1" = "--profile" ] && [ "$2" = "acp" ] && [ "$3" = "--patch" ] && [ -f "$4" ] || exit 2
pwd -P > "$root/isolation"
printf '%s\n' "$4" > "$root/patch"
printf x >> "$root/starts"
hang() {
    /bin/sleep 60 &
    printf '%s %s\n' "$$" "$!" > "$root/pids"
    wait
}
while IFS= read -r line; do
    printf '%s\n' "$line" >> "$root/requests"
    case "$line" in
        *'"method":"initialize"'*)
            case "$line" in *'"jsonrpc":"2.0"'*) ;; *) exit 3;; esac
            printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
            ;;
        *'"method":"session/new"'*)
            if [ -f "$root/hang-session" ]; then
                hang
            elif [ -f "$root/permission" ]; then
                printf '%s\n' '{"jsonrpc":"2.0","id":"permission","method":"session/request_permission","params":{}}'
            elif [ -f "$root/fail-session" ]; then
                printf '%s\n' '{"jsonrpc":"2.0","id":2,"error":{"code":-32603,"message":"secret-fixture-token"}}'
            else
                printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{}}' '{"jsonrpc":"2.0","id":44,"result":{}}'
                cat "$root/default.json"
            fi
            ;;
        *'"method":"session/set_config_option"'*)
            case "$line" in
                *'second/api'*) cat "$root/second.json" ;;
                *'third'*) cat "$root/third.json" ;;
                *) exit 4 ;;
            esac
            ;;
        *'"method":"session/close"'*)
            if [ -f "$root/hang-close" ]; then hang; fi
            case "$line" in
                *'"id":3'*) id=3 ;;
                *'"id":4'*) id=4 ;;
                *) exit 5 ;;
            esac
            printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
            ;;
        *'"method":"session/prompt"'*) exit 6 ;;
    esac
done
printf x >> "$root/exits"
"#,
    )
    .unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    let mut config = [
        "agent-default-model",
        "llm-deepseek",
        "llm-deepseek-account",
        "llm-pi-ai",
        "credentials",
        "authorization",
        "deepseek-account",
    ]
    .map(|id| serde_json::json!({"id":id, "name":format!("fixture/{id}"), "config":{}}))
    .to_vec();
    config[4]["name"] = serde_json::json!("@deepseek-ai/dsh-credentials-local");
    config[0]["config"] =
        serde_json::json!({"provider":"first","model":"same","reasoningEffort":"low"});
    let web = serde_yaml_ng::to_string(&config).unwrap();
    fs::write(dir.join("web.yml"), &web).unwrap();
    fs::write(dir.join("headless.yml"), web).unwrap();
    config.extend(
        [
            ("acp", "@deepseek-ai/dsh-acp"),
            (
                "session-persistence-jsonl",
                "@deepseek-ai/dsh-session-persistence-jsonl",
            ),
            ("storage-json", "@deepseek-ai/dsh-storage-json"),
            ("session-query-sqlite", "fixture/session-query-sqlite"),
            ("session-title-llm", "fixture/session-title-llm"),
        ]
        .map(|(id, name)| serde_json::json!({"id":id,"name":name,"config":{}})),
    );
    fs::write(
        dir.join("acp.yml"),
        serde_yaml_ng::to_string(&config).unwrap(),
    )
    .unwrap();
    write_deepseek_responses(dir, "low");
    executable.to_string_lossy().into_owned()
}

fn write_deepseek_responses(dir: &Path, default_effort: &str) {
    let first = r#"["first","same"]"#;
    let second = r#"[ "second/api", "same" ]"#;
    let third = r#"["third","plain"]"#;
    let groups = serde_json::json!([
        {"group":"first","name":"First","options":[
            {"value":first,"name":"Same"}, {"value":second,"name":"Wrong group"},
            {"value":"not a selector","name":"Malformed"}
        ]},
        {"group":"second/api","name":"Second","options":[{"value":second,"name":"Same"}]},
        {"group":"third","name":"Third","options":[{"value":third,"name":"Plain"}]}
    ]);
    for (file, id, current, levels) in [
        (
            "default.json",
            2,
            first,
            Some((default_effort, default_effort)),
        ),
        ("second.json", 3, second, Some(("", "high"))),
        ("third.json", 3, third, None),
    ] {
        let mut options = vec![serde_json::json!({
            "id":"model", "currentValue":current, "options":groups
        })];
        if let Some((chosen, effort)) = levels {
            options.push(serde_json::json!({
                "id":"reasoning_effort","currentValue":chosen,"options":[
                    {"value":"","name":"Provider default"},{"value":effort,"name":effort}
                ]
            }));
        }
        let payload = serde_json::json!({"configOptions":options,"sessionId":"fixture-session"});
        fs::write(
            dir.join(file),
            serde_json::json!({"jsonrpc":"2.0","id":id,"result":payload}).to_string() + "\n",
        )
        .unwrap();
    }
}

fn deepseek_model<'a>(catalog: &'a CliModelCatalog, id: &str) -> &'a pivor_core::CliModel {
    catalog.models.iter().find(|model| model.id == id).unwrap()
}

#[tokio::test]
async fn deepseek_queries_exact_routes_and_merges_memory_only_catalogs() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let executable = deepseek_fixture(dir);
    let environment =
        ExecutableEnvironment::from_paths([PathBuf::from("/usr/bin"), PathBuf::from("/bin")]);
    let cache_path = dir.join("model-catalog.json");
    let discovery = ModelDiscovery::with_cache_path(cache_path.clone());
    let query = |refresh, model| {
        discovery.query(CliId::Deepseek, &executable, &environment, refresh, model)
    };
    let catalog = query(false, None).await.unwrap();
    assert_eq!(catalog.models.len(), 3);
    assert_eq!(catalog.default_model.as_deref(), Some(FIRST_ROUTE));
    assert_eq!(catalog.reasoning_efforts, ["low"]);
    assert_eq!(
        deepseek_model(&catalog, SECOND_ROUTE).name,
        "Same · second/api"
    );
    assert_eq!(
        deepseek_model(&catalog, SECOND_ROUTE).reasoning_efforts_known,
        Some(false)
    );
    assert_eq!(
        deepseek_model(&catalog, FIRST_ROUTE)
            .default_reasoning_effort
            .as_deref(),
        Some("low")
    );
    let (one, two) = tokio::join!(
        query(false, Some(SECOND_ROUTE)),
        query(false, Some(SECOND_ROUTE))
    );
    for catalog in [one.unwrap(), two.unwrap()] {
        assert_eq!(catalog.default_model.as_deref(), Some(FIRST_ROUTE));
        assert_eq!(catalog.reasoning_efforts, ["low", "high"]);
        let second = deepseek_model(&catalog, SECOND_ROUTE);
        assert_eq!(second.reasoning_efforts, ["high"]);
        assert_eq!(second.default_reasoning_effort, None);
        assert_eq!(second.reasoning_efforts_known, Some(true));
    }
    assert_eq!(fs::read(dir.join("starts")).unwrap(), b"xx");
    let catalog = query(false, Some(THIRD_ROUTE)).await.unwrap();
    let third = deepseek_model(&catalog, THIRD_ROUTE);
    assert_eq!(third.reasoning_efforts, Vec::<String>::new());
    assert_eq!(third.reasoning_efforts_known, Some(true));
    assert_eq!(catalog.reasoning_efforts, ["low", "high"]);
    assert_eq!(fs::read(dir.join("exits")).unwrap(), b"xxx");
    assert!(!Path::new(fs::read_to_string(dir.join("patch")).unwrap().trim()).exists());
    assert!(!Path::new(fs::read_to_string(dir.join("isolation")).unwrap().trim()).exists());
    let requests = fs::read_to_string(dir.join("requests")).unwrap();
    let requests: Vec<Value> = requests
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(
        requests
            .iter()
            .all(|request| request["method"] != "session/prompt")
    );
    assert_eq!(
        requests[0]["params"],
        serde_json::json!({
            "protocolVersion":1,"clientCapabilities":{},"clientInfo":{"name":"pivor"}
        })
    );
    assert_eq!(requests[1]["params"]["mcpServers"], serde_json::json!([]));
    assert_eq!(
        requests[5]["params"]["value"],
        r#"[ "second/api", "same" ]"#
    );
    assert_eq!(requests[6]["method"], "session/close");
    assert!(!cache_path.exists());
    let restarted = ModelDiscovery::with_cache_path(cache_path);
    assert!(
        restarted
            .cached_efforts(CliId::Deepseek, &executable, &environment)
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn deepseek_rejects_cross_provider_efforts_and_preserves_success_on_failed_refresh() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let executable = deepseek_fixture(dir);
    let environment =
        ExecutableEnvironment::from_paths([PathBuf::from("/usr/bin"), PathBuf::from("/bin")]);
    let discovery = ModelDiscovery::default();
    let query = |refresh, model| {
        discovery.query(CliId::Deepseek, &executable, &environment, refresh, model)
    };
    let validate =
        |model, effort| discovery.resolve_deepseek_model(&executable, &environment, model, effort);
    validate(Some(SECOND_ROUTE), Some("high")).await.unwrap();
    assert_eq!(
        validate(Some(SECOND_ROUTE), Some("low"))
            .await
            .unwrap_err()
            .code,
        "unsupported_reasoning_effort"
    );
    assert_eq!(
        validate(None, Some("high")).await.unwrap_err().code,
        "unsupported_reasoning_effort"
    );
    assert_eq!(
        validate(Some("missing/same"), None).await.unwrap_err().code,
        "unsupported_model_override"
    );
    assert_eq!(
        query(false, Some("missing/same")).await.unwrap_err().code,
        "unsupported_model_override"
    );
    assert_eq!(fs::read(dir.join("starts")).unwrap(), b"x");
    fs::write(dir.join("fail-session"), "").unwrap();
    let error = query(true, None).await.unwrap_err();
    assert_eq!(error.code, "model_query_failed");
    assert!(!error.message.contains("secret-fixture-token"));
    assert_eq!(
        query(false, None).await.unwrap().reasoning_efforts,
        ["low", "high"]
    );
    fs::remove_file(dir.join("fail-session")).unwrap();
    fs::write(dir.join("fail-export"), "").unwrap();
    let error = query(true, Some(SECOND_ROUTE)).await.unwrap_err();
    assert_eq!(error.code, "model_query_failed");
    assert!(!error.message.contains("secret-fixture-token"));
    assert_eq!(
        query(false, None).await.unwrap().reasoning_efforts,
        ["low", "high"]
    );
    validate(None, None).await.unwrap();
    fs::remove_file(dir.join("fail-export")).unwrap();
    write_deepseek_responses(dir, "medium");
    let key = cache_key(CliId::Deepseek, &executable, &environment);
    {
        let mut cache = discovery.cache.lock().await;
        let entry = cache.get_mut(&key).unwrap();
        assert_eq!(
            entry.expires_at,
            entry.queried_at.map(|at| at + Duration::from_secs(300))
        );
        entry.expires_at = Some(Instant::now());
    }
    assert!(
        discovery
            .cached_efforts(CliId::Deepseek, &executable, &environment)
            .await
            .is_empty()
    );
    assert_eq!(
        query(false, None).await.unwrap().reasoning_efforts,
        ["medium"]
    );
}

#[tokio::test]
async fn deepseek_cancels_reverse_permission_requests_and_cleans_isolation() {
    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let executable = deepseek_fixture(dir);
    fs::write(dir.join("permission"), "").unwrap();
    let environment =
        ExecutableEnvironment::from_paths([PathBuf::from("/usr/bin"), PathBuf::from("/bin")]);
    let discovery = ModelDiscovery::default();
    let error = discovery
        .query(CliId::Deepseek, &executable, &environment, false, None)
        .await
        .unwrap_err();
    assert_eq!(error.code, "model_query_cancelled");
    let requests = fs::read_to_string(dir.join("requests")).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(requests.lines().last().unwrap()).unwrap(),
        serde_json::json!({"jsonrpc":"2.0","id":"permission","result":{"outcome":{"outcome":"cancelled"}}}),
    );
    assert!(
        discovery
            .cached_efforts(CliId::Deepseek, &executable, &environment)
            .await
            .is_empty()
    );
    assert!(!Path::new(fs::read_to_string(dir.join("patch")).unwrap().trim()).exists());
    assert!(!Path::new(fs::read_to_string(dir.join("isolation")).unwrap().trim()).exists());
}

#[tokio::test]
async fn deepseek_timeouts_terminate_the_process_tree_and_remove_isolation() {
    for (phase, timeout, message) in [
        (
            "hang-web-export",
            Duration::from_secs(1),
            "The query timed out",
        ),
        (
            "hang-session",
            Duration::from_secs(1),
            "The query timed out",
        ),
        (
            "hang-close",
            Duration::from_secs(5),
            "session close timed out",
        ),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let dir = directory.path();
        let executable = deepseek_fixture(dir);
        fs::write(dir.join(phase), "").unwrap();
        let mut environment =
            ExecutableEnvironment::from_paths([PathBuf::from("/usr/bin"), PathBuf::from("/bin")]);
        environment.home = Some(dir.to_owned());
        let discovery = ModelDiscovery::default();
        let error = discovery
            .query_with_timeout(
                CliId::Deepseek,
                &executable,
                &environment,
                false,
                None,
                timeout,
            )
            .await
            .unwrap_err();
        assert_eq!(error.code, "model_query_failed");
        assert!(
            error.message.contains(message),
            "{phase}: {}",
            error.message
        );
        assert!(deepseek_query_reclaimed(dir), "{phase}");
    }
}

#[tokio::test]
async fn deepseek_cancelled_query_terminates_the_process_tree_and_removes_isolation() {
    for phase in ["hang-acp-export", "hang-session", "hang-close"] {
        let directory = tempfile::tempdir().unwrap();
        let dir = directory.path();
        let executable = deepseek_fixture(dir);
        fs::write(dir.join(phase), "").unwrap();
        let mut environment =
            ExecutableEnvironment::from_paths([PathBuf::from("/usr/bin"), PathBuf::from("/bin")]);
        environment.home = Some(dir.to_owned());
        let task = tokio::spawn(async move {
            ModelDiscovery::default()
                .query(CliId::Deepseek, &executable, &environment, false, None)
                .await
        });
        tokio::time::timeout(Duration::from_secs(5), async {
            while !dir.join("pids").is_file() || !dir.join("isolation").is_file() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        tokio::time::timeout(Duration::from_secs(4), async {
            while !deepseek_query_reclaimed(dir) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| {
            panic!("Harness query resources remained after cancellation in {phase}")
        });
    }
}

fn deepseek_query_reclaimed(dir: &Path) -> bool {
    let pids = fs::read_to_string(dir.join("pids")).unwrap();
    let pids: Vec<i32> = pids
        .split_whitespace()
        .map(|pid| pid.parse().unwrap())
        .collect();
    assert_eq!(pids.len(), 2);
    let exited = pids.into_iter().all(|pid| {
        let status = unsafe { libc::kill(pid, 0) };
        let missing =
            status == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        #[cfg(target_os = "linux")]
        return missing
            || fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .and_then(|stat| {
                    stat.rsplit_once(") ")
                        .map(|(_, fields)| fields.starts_with("Z "))
                })
                .unwrap_or(false);
        #[cfg(not(target_os = "linux"))]
        missing
    });
    let removed = |name| {
        fs::read_to_string(dir.join(name)).is_ok_and(|path| !Path::new(path.trim()).exists())
    };
    exited && removed("isolation") && (!dir.join("patch").is_file() || removed("patch"))
}

#[tokio::test]
async fn deepseek_submission_and_summary_settings_validate_the_effective_model() {
    use crate::{TaskManager, service_log::ServiceLog, storage::Store};
    use pivor_core::{
        ContextSummaryStatus, HandoffTaskRequest, PermissionMode, ResumeTaskRequest, ServiceOrigin,
        StartTaskRequest, TaskState,
    };

    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path().canonicalize().unwrap();
    fs::create_dir(dir.join("logs")).unwrap();
    let executable = deepseek_fixture(&dir);
    fs::write(dir.join("fail-session"), "").unwrap();
    let store = Store::open(&dir.join("pivor.sqlite3")).await.unwrap();
    let manager = TaskManager::new(
        store,
        dir.clone(),
        Arc::new(ServiceLog::new(dir.clone())),
        ServiceOrigin::Cli,
    );
    let mut settings = manager.settings().await.unwrap();
    let deepseek = settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Deepseek)
        .unwrap();
    deepseek.executable = executable;
    deepseek.enabled = true;
    deepseek.permission = PermissionMode::AllowEdits;
    manager.save_settings(settings).await.unwrap();
    let mut request: StartTaskRequest = serde_json::from_value(serde_json::json!({
        "cli_id": "deepseek", "cwd": dir, "prompt": "fixture", "permission": "read_only"
    }))
    .unwrap();
    let task = manager.start(request.clone()).await.unwrap();
    let task = manager.wait(&task.id, 5, None).await.unwrap();
    assert_eq!(task.state, TaskState::Succeeded);
    assert_eq!(task.resolved_model.as_deref(), Some(FIRST_ROUTE));
    assert!(!dir.join("starts").exists());

    request.model = Some(SECOND_ROUTE.into());
    assert_eq!(
        manager.start(request.clone()).await.unwrap_err().code,
        "model_query_failed"
    );
    fs::remove_file(dir.join("fail-session")).unwrap();
    request.model = Some("missing/same".into());
    assert_eq!(
        manager.start(request.clone()).await.unwrap_err().code,
        "unsupported_model_override"
    );
    request.model = Some(SECOND_ROUTE.into());
    request.reasoning_effort = Some("low".into());
    assert_eq!(
        manager.start(request.clone()).await.unwrap_err().code,
        "unsupported_reasoning_effort"
    );
    assert_eq!(
        manager
            .tasks(pivor_core::TaskKind::Standard)
            .await
            .unwrap()
            .len(),
        1
    );

    let mut settings = manager.settings().await.unwrap();
    settings.context_summary.enabled = true;
    settings.context_summary.cli_id = Some(CliId::Deepseek);
    settings.context_summary.model = Some(SECOND_ROUTE.into());
    settings.context_summary.reasoning_effort = Some("low".into());
    assert_eq!(
        manager
            .save_settings(settings.clone())
            .await
            .unwrap_err()
            .code,
        "unsupported_reasoning_effort"
    );
    settings.context_summary.model = None;
    settings.context_summary.reasoning_effort = Some("low".into());
    manager.save_settings(settings).await.unwrap();
    let web_config = fs::read_to_string(dir.join("web.yml")).unwrap();
    fs::write(
        dir.join("web.yml"),
        web_config
            .replace("provider: first", "provider: second/api")
            .replace("reasoningEffort: low", "reasoningEffort: high"),
    )
    .unwrap();
    request.model = None;
    request.reasoning_effort = Some("low".into());
    request.prompt = "effort-only fixture".into();
    let effort_only = manager.start(request.clone()).await.unwrap();
    let effort_only = manager.wait(&effort_only.id, 5, None).await.unwrap();
    assert_eq!(effort_only.state, TaskState::Succeeded);
    assert_eq!(effort_only.resolved_model.as_deref(), Some(FIRST_ROUTE));
    assert_eq!(
        effort_only.resolved_reasoning_effort.as_deref(),
        Some("low")
    );
    let patch: serde_yaml_ng::Value =
        serde_yaml_ng::from_slice(&fs::read(dir.join("runtime-patch.yml")).unwrap()).unwrap();
    assert_eq!(patch[0]["config"]["provider"], "first");
    assert_eq!(patch[0]["config"]["reasoningEffort"], "low");

    let resume: ResumeTaskRequest = serde_json::from_value(serde_json::json!({
        "task_id":task.id,"prompt":"resume","model":SECOND_ROUTE,"reasoning_effort":"high",
        "permission": PermissionMode::ReadOnly
    }))
    .unwrap();
    let resumed = manager.resume(resume).await.unwrap();
    let resumed = manager.wait(&resumed.id, 5, None).await.unwrap();
    assert_eq!(resumed.state, TaskState::Succeeded);
    assert_eq!(resumed.provider_session_id, task.provider_session_id);
    assert_eq!(resumed.resolved_model.as_deref(), Some(SECOND_ROUTE));
    assert_eq!(resumed.resolved_reasoning_effort.as_deref(), Some("high"));
    let args = fs::read_to_string(dir.join("headless-args")).unwrap();
    assert!(args.contains("--permission-mode\nread-only\n--approval-policy\nnever"));
    assert!(args.contains("--session-id\nfixture-native"));
    let patch: serde_yaml_ng::Value =
        serde_yaml_ng::from_slice(&fs::read(dir.join("runtime-patch.yml")).unwrap()).unwrap();
    assert_eq!(patch[0]["config"]["provider"], "second/api");
    assert_eq!(patch[0]["config"]["reasoningEffort"], "high");

    request.model = None;
    request.reasoning_effort = None;
    request.prompt = "long-history".into();
    let source = manager.start(request).await.unwrap();
    let source = manager.wait(&source.id, 5, None).await.unwrap();
    assert_eq!(source.state, TaskState::Succeeded);
    assert_eq!(source.resolved_model.as_deref(), Some(SECOND_ROUTE));
    let handoff: HandoffTaskRequest = serde_json::from_value(serde_json::json!({
        "source_task_id": source.id, "cli_id":"deepseek", "prompt":"review",
        "history_scope":"session", "include_output":true
    }))
    .unwrap();
    let target = manager.handoff(handoff).await.unwrap();
    let target = manager.wait(&target.id, 5, None).await.unwrap();
    let handoff = target.handoff.unwrap();
    assert_eq!(
        handoff.summary_status,
        Some(ContextSummaryStatus::Summarized)
    );
    let summary = manager
        .task(handoff.summary_task_id.as_deref().unwrap())
        .await
        .unwrap();
    assert_eq!(summary.state, TaskState::Succeeded);
    assert_eq!(summary.permission, Some(PermissionMode::ReadOnly));
    assert_eq!(summary.resolved_model.as_deref(), Some(FIRST_ROUTE));
    assert_eq!(summary.resolved_reasoning_effort.as_deref(), Some("low"));
    let patch: serde_yaml_ng::Value =
        serde_yaml_ng::from_slice(&fs::read(dir.join("summary-patch.yml")).unwrap()).unwrap();
    assert_eq!(patch[0]["config"]["provider"], "first");
    assert_eq!(patch[0]["config"]["reasoningEffort"], "low");
    let args = fs::read_to_string(dir.join("summary-args")).unwrap();
    assert!(args.starts_with("--profile\nheadless\n--patch\n"));
    assert!(args.contains("--permission-mode\nread-only\n--approval-policy\nnever\n--\n"));
    assert!(!Path::new(&summary.cwd).exists());
}
