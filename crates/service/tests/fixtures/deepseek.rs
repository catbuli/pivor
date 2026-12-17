use crate::{emit, write_heartbeat};
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::{self, BufRead, Write},
    path::Path,
};

const MODEL_EXPORT: &str = "- id: agent-default-model
  name: '@deepseek-ai/dsh-agent-default-model'
  config:
    provider: deepseek-official
    model: deepseek-flash
    reasoningEffort: max
- id: llm-deepseek
  name: '@deepseek-ai/dsh-llm-deepseek-api-key'
- id: llm-deepseek-account
  name: '@deepseek-ai/dsh-llm-deepseek-account'
- id: llm-pi-ai
  name: '@deepseek-ai/dsh-llm-pi-ai'
- id: credentials
  name: '@deepseek-ai/dsh-credentials-local'
- id: authorization
  name: '@deepseek-ai/dsh-authorization'
- id: deepseek-account
  name: '@deepseek-ai/dsh-deepseek-account'
";

const ACP_EXPORT: &str = "- id: acp
  name: '@deepseek-ai/dsh-acp'
  config:
    provider: native-acp
    model: native-model
- id: session-persistence-jsonl
  name: '@deepseek-ai/dsh-session-persistence-jsonl'
  config:
    root: '~/.dsh/sessions'
- id: storage-json
  name: '@deepseek-ai/dsh-storage-json'
  config:
    root: '~/.dsh/storages'
- id: session-query-sqlite
  name: '@deepseek-ai/dsh-session-query-sqlite'
- id: session-title-llm
  name: '@deepseek-ai/dsh-session-title-llm'
";

const MODEL_GROUPS: &[(&str, &[&str])] = &[
    ("deepseek-official", &["deepseek-flash"]),
    ("deepseek-account", &["deepseek-flash"]),
    ("custom", &["deepseek-flash", "vendor/model-v1"]),
];

pub(super) fn dump_config(profile: &str) {
    assert!(matches!(profile, "web" | "headless" | "acp"));
    if Path::new("fixture-block-config-export").is_file() {
        write_heartbeat("fixture-config-heartbeat");
    }
    if profile == "web"
        && let Some(home) = discovery_home("web-home")
    {
        assert!(!home.join(".credentials.yaml").exists());
        prepare_profile(&home, profile);
        print!("{MODEL_EXPORT}");
        return;
    } else if profile == "acp" {
        prepare_profile(&discovery_home("acp-home").unwrap(), profile);
        print!("{MODEL_EXPORT}{ACP_EXPORT}");
        return;
    }
    match fs::read_to_string(format!("fixture-harness-{profile}.yml")) {
        Ok(contents) => print!("{contents}"),
        Err(error) if error.kind() == io::ErrorKind::NotFound => print!("{MODEL_EXPORT}"),
        Err(error) => panic!("{error}"),
    }
}

fn discovery_home(name: &str) -> Option<std::path::PathBuf> {
    let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
    let home = std::env::var_os("DSH_HOME").map(std::path::PathBuf::from)?;
    let home = home.canonicalize().ok()?;
    (home == cwd.join(name)).then_some(home)
}

fn prepare_profile(home: &Path, profile: &str) {
    let directory = home.join("profiles").join(profile);
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join("cordis.yml"), "[]\n").unwrap();
    for (name, contents) in [
        ("package.json", "{}"),
        ("cordis.patch.yml", "[]\n"),
        ("pnpm-workspace.yaml", "{}\n"),
    ] {
        let path = directory.join(name);
        if !path.exists() {
            fs::write(path, contents).unwrap();
        }
    }
}

fn patch(path: &str) -> Vec<Value> {
    serde_yaml_ng::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn entry<'a>(patch: &'a [Value], id: &str) -> &'a Value {
    patch.iter().find(|entry| entry["id"] == id).unwrap()
}

fn route(config: &Value) -> [&str; 2] {
    [
        config["provider"]
            .as_str()
            .filter(|value| !value.is_empty())
            .unwrap(),
        config["model"]
            .as_str()
            .filter(|value| !value.is_empty())
            .unwrap(),
    ]
}

pub(super) fn capture_headless_patch(arguments: &[String]) {
    assert_eq!(&arguments[..3], ["--profile", "headless", "--patch"]);
    assert_eq!(arguments[4], "--json");
    let path = &arguments[3];
    let patch = patch(path);
    let config = &entry(&patch, "agent-default-model")["config"];
    route(config);
    if let Some(effort) = config.get("reasoningEffort") {
        assert!(effort.as_str().is_some_and(|effort| !effort.is_empty()));
    }
    fs::copy(path, "fixture-harness-runtime.yml").unwrap();
}

fn config_options(current: [&str; 2]) -> Value {
    let groups = MODEL_GROUPS
        .iter()
        .map(|(provider, models)| {
            let options = models
                .iter()
                .map(|model| json!({"value": json!([provider, model]).to_string(), "name": model}))
                .collect::<Vec<_>>();
            json!({"group": provider, "name": provider, "options": options})
        })
        .collect::<Vec<_>>();
    let mut options = vec![json!({
        "id": "model", "category": "model", "type": "select", "name": "Model",
        "currentValue": json!(current).to_string(), "options": groups
    })];
    let (default, levels): (&str, &[&str]) = match current {
        ["deepseek-official", "deepseek-flash"] => ("max", &["low", "max"]),
        ["deepseek-account", "deepseek-flash"] => ("high", &["high", "max"]),
        ["custom", "deepseek-flash"] => ("", &["", "medium"]),
        ["custom", "vendor/model-v1"] => return json!(options),
        _ => panic!("Unexpected DeepSeek route {current:?}"),
    };
    options.push(json!({
        "id": "reasoning_effort", "category": "thought_level", "type": "select",
        "name": "Reasoning Effort", "currentValue": default,
        "options": levels.iter().map(|level| json!({"value": level, "name": level})).collect::<Vec<_>>()
    }));
    json!(options)
}

pub(super) fn run_acp(path: &str) {
    let home = discovery_home("acp-home").unwrap();
    prepare_profile(&home, "acp");
    let patch = patch(path);
    assert_eq!(entry(&patch, "credentials")["config"]["watch"], false);
    let default = route(&entry(&patch, "agent-default-model")["config"]);
    assert_eq!(route(&entry(&patch, "acp")["config"]), default);
    for id in ["session-query-sqlite", "session-title-llm"] {
        assert_eq!(entry(&patch, id)["disabled"], true);
    }
    let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
    let storage = [
        ("session-persistence-jsonl", "sessions"),
        ("storage-json", "storages"),
    ]
    .map(|(id, directory)| {
        let root = Path::new(entry(&patch, id)["config"]["root"].as_str().unwrap());
        assert_eq!(root.parent().unwrap().canonicalize().unwrap(), cwd);
        assert_eq!(root.file_name().unwrap(), directory);
        root.to_path_buf()
    });
    let executable = std::env::current_exe().unwrap();
    let mut trace = match OpenOptions::new()
        .append(true)
        .open(executable.with_extension("acp.jsonl"))
    {
        Ok(file) => Some(file),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => panic!("{error}"),
    };
    let session = "fixture-acp-session";
    let mut expected = "initialize";
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let request: Value = serde_json::from_str(&line).unwrap();
        if let Some(trace) = &mut trace {
            writeln!(trace, "{line}").unwrap();
        }
        assert_eq!(request["jsonrpc"], "2.0");
        let id = &request["id"];
        assert!(id.is_number());
        let params = &request["params"];
        let method = request["method"].as_str().unwrap();
        assert!(
            method == expected
                || (expected == "session/set_config_option" && method == "session/close"),
            "Unexpected ACP method {method} while expecting {expected}"
        );
        let result = match method {
            "initialize" => {
                assert_eq!(params["protocolVersion"], 1);
                expected = "session/new";
                json!({"protocolVersion": 1, "agentCapabilities": {}})
            }
            "session/new" => {
                assert_eq!(
                    Path::new(params["cwd"].as_str().unwrap())
                        .canonicalize()
                        .unwrap(),
                    cwd
                );
                assert_eq!(params["mcpServers"], json!([]));
                if executable.with_extension("fail-acp").is_file() {
                    emit(json!({"jsonrpc": "2.0", "id": id, "error": {
                        "code": -32603, "message": "fixture ACP session creation failed"
                    }}));
                    return;
                }
                for directory in &storage {
                    fs::create_dir(directory).unwrap();
                    fs::write(directory.join(session), "").unwrap();
                }
                expected = "session/set_config_option";
                json!({"sessionId": session, "configOptions": config_options(default)})
            }
            "session/set_config_option" => {
                assert_eq!(params["sessionId"], session);
                assert_eq!(params["configId"], "model");
                let current: [&str; 2] =
                    serde_json::from_str(params["value"].as_str().unwrap()).unwrap();
                expected = "session/close";
                json!({"configOptions": config_options(current)})
            }
            "session/close" => {
                assert_eq!(params["sessionId"], session);
                expected = "EOF";
                json!({})
            }
            _ => panic!("Unexpected DeepSeek ACP method {method}"),
        };
        emit(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }
    assert_eq!(expected, "EOF");
}
