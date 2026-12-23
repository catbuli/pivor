use crate::{emit, write_heartbeat};
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::{self, BufRead, Write},
    path::Path,
    time::Duration,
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
- id: acp-app-startup
  name: '@deepseek-ai/dsh-acp-app'
- id: sandbox
  name: '@deepseek-ai/dsh-sandbox-local'
- id: subprocess
  name: '@deepseek-ai/dsh-subprocess-local'
- id: fs-sandbox
  name: '@deepseek-ai/dsh-fs-sandbox'
- id: tool-fs
  name: '@deepseek-ai/dsh-tool-fs'
- id: shell-env
  name: '@deepseek-ai/dsh-shell-env'
- id: working-directory
  name: '@deepseek-ai/dsh-working-directory'
- id: working-directory-context
  name: '@deepseek-ai/dsh-working-directory-context'
- id: bash-sandbox
  name: '@deepseek-ai/dsh-bash-sandbox'
- id: tool-bash
  name: '@deepseek-ai/dsh-tool-bash'
- id: pwsh-sandbox
  name: '@deepseek-ai/dsh-pwsh-sandbox'
- id: tool-pwsh
  name: '@deepseek-ai/dsh-tool-pwsh'
- id: sandbox-policy
  name: '@deepseek-ai/dsh-sandbox-policy'
  config:
    mode: workspace-write
- id: approval
  name: '@deepseek-ai/dsh-user-approval'
  config:
    policy: ask
- id: permission
  name: '@deepseek-ai/dsh-permission-presets'
  config:
    defaultPreset: workspace-write
    presets:
      read-only:
        sandbox: read-only
        approval: ask
      workspace-write:
        sandbox: workspace-write
        approval: ask
      danger-full-access:
        sandbox: danger-full-access
        approval: never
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

const ACP_EXECUTOR_EXPORT: &str = "- id: tool-executor-native
  name: '@deepseek-ai/dsh-tool-executor-native'
- id: tool-working-directory
  name: '@deepseek-ai/dsh-tool-working-directory'
";

const ACP_REGISTRY_EXPORT: &str = "- id: tool-registry-native
  name: '@deepseek-ai/dsh-tool-registry-native'
";

const HEADLESS_EXPORT: &str = "- id: headless-startup
  name: '@deepseek-ai/dsh-headless/startup'
- id: headless-runner
  name: '@deepseek-ai/dsh-headless'
- id: sandbox-policy
  name: '@deepseek-ai/dsh-sandbox-policy'
  inject: [headlessStartup]
  config:
    additionalWritableRoots: !!js ctx.headlessStartup.additionalWritableRoots
- id: approval
  name: '@deepseek-ai/dsh-user-approval'
- id: permission
  name: '@deepseek-ai/dsh-permission-presets'
  config:
    presets:
      read-only:
        sandbox: read-only
        approval: ask
      workspace-write:
        sandbox: workspace-write
        approval: ask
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
        if let Some(home) = discovery_home("acp-home") {
            prepare_profile(&home, profile);
        }
        let native = if uses_tool_registry() {
            ACP_REGISTRY_EXPORT
        } else {
            ACP_EXECUTOR_EXPORT
        };
        print!("{MODEL_EXPORT}{ACP_EXPORT}{native}");
        return;
    }
    match fs::read_to_string(format!("fixture-harness-{profile}.yml")) {
        Ok(contents) => print!("{contents}"),
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                && profile == "headless"
                && Path::new("fixture-harness-native-permissions").is_file() =>
        {
            print!("{MODEL_EXPORT}{HEADLESS_EXPORT}");
        }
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

fn reasoning_levels(current: [&str; 2]) -> Option<(&'static str, &'static [&'static str])> {
    match current {
        ["deepseek-official", "deepseek-flash"] => Some(("max", &["low", "max"])),
        ["deepseek-account", "deepseek-flash"] => Some(("high", &["high", "max"])),
        ["custom", "deepseek-flash"] => Some(("", &["", "medium"])),
        ["custom", "vendor/model-v1"] => None,
        _ => panic!("Unexpected DeepSeek route {current:?}"),
    }
}

fn config_options(current: [&str; 2], effort: Option<&str>) -> Value {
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
    let Some((default, levels)) = reasoning_levels(current) else {
        return json!(options);
    };
    options.push(json!({
        "id": "reasoning_effort", "category": "thought_level", "type": "select",
        "name": "Reasoning Effort", "currentValue": effort.unwrap_or(default),
        "options": levels.iter().map(|level| json!({"value": level, "name": level})).collect::<Vec<_>>()
    }));
    json!(options)
}

const STREAM_UPDATES: [&str; 4] = ["thought", "message", "config", "usage"];
const TOOL_TITLES: [&str; 4] = ["write", "edit", "bash", "pwsh"];
const PERMISSION_VARIANTS: [&str; 4] = ["unknown-tool", "full-access", "ambiguous", "multiple"];

struct Scenario {
    enabled: bool,
    turn: String,
    resume: Vec<String>,
    stream: Vec<String>,
    tool: String,
    permission: String,
    result: String,
    close_failure: bool,
    cancel: String,
    capabilities: Option<Value>,
}

impl Scenario {
    fn from_env() -> Self {
        let turn = switch("PIVOR_FIXTURE_DSH_ACP_TURN");
        let resume = switch("PIVOR_FIXTURE_DSH_ACP_RESUME");
        let stream = switch("PIVOR_FIXTURE_DSH_ACP_STREAM");
        let tool = switch("PIVOR_FIXTURE_DSH_ACP_TOOL");
        let permission = switch("PIVOR_FIXTURE_DSH_ACP_PERMISSION");
        let result = switch("PIVOR_FIXTURE_DSH_ACP_RESULT");
        let close = switch("PIVOR_FIXTURE_DSH_ACP_CLOSE");
        let cancel = switch("PIVOR_FIXTURE_DSH_ACP_CANCEL");
        let capabilities = switch("PIVOR_FIXTURE_DSH_ACP_CAPABILITIES");
        let enabled = !turn.is_empty()
            || !resume.is_empty()
            || !stream.is_empty()
            || !tool.is_empty()
            || !permission.is_empty()
            || !result.is_empty()
            || !close.is_empty()
            || !cancel.is_empty()
            || !capabilities.is_empty();
        let turn = single(
            &turn,
            &["end_turn", "cancelled", "max_tokens", "refusal"],
            "turn",
        );
        let turn = if turn.is_empty() {
            "end_turn".to_owned()
        } else {
            turn
        };
        let capabilities = if capabilities.is_empty() {
            None
        } else {
            let value: Value = serde_json::from_str(&capabilities).unwrap();
            assert!(
                value.is_object(),
                "Invalid DeepSeek fixture capabilities {capabilities}"
            );
            Some(value)
        };
        Self {
            enabled,
            turn,
            resume: listed(
                &resume,
                &["config-options", "no-session-id", "not-found"],
                "resume",
            ),
            stream: listed(&stream, &STREAM_UPDATES, "stream"),
            tool: single(&tool, &TOOL_TITLES, "tool"),
            permission: single(&permission, &PERMISSION_VARIANTS, "permission"),
            result: single(
                &result,
                &[
                    "missing-update",
                    "invalid-frame",
                    "eof",
                    "crash",
                    "on-cancel",
                ],
                "result",
            ),
            close_failure: !single(&close, &["fail"], "close").is_empty(),
            cancel: single(&cancel, &["slow", "stall"], "cancel"),
            capabilities,
        }
    }
}

#[derive(Default)]
struct Turn {
    id: Value,
    stop: String,
    pending: Vec<(Value, &'static str)>,
    outcomes: Vec<&'static str>,
    cancelled: bool,
}

impl Turn {
    fn ready(&self) -> bool {
        self.pending.is_empty() && (self.cancelled || self.stop != "cancelled")
    }

    fn request(&mut self, session: &str, call: &'static str, permission: &str) {
        let id = self.pending.len();
        let call = match permission {
            "unknown-tool" => "unknown-call",
            _ => call,
        };
        emit(permission_request(id, session, call, permission));
        self.pending.push((json!(id), call));
    }
}

fn switch(name: &str) -> String {
    let value = std::env::var(name).unwrap_or_default();
    value.trim().to_owned()
}

fn uses_tool_registry() -> bool {
    switch("PIVOR_FIXTURE_DSH_ACP_TOOL_REGISTRY") == "1"
}

fn single(value: &str, allowed: &[&str], name: &str) -> String {
    assert!(
        value.is_empty() || allowed.contains(&value),
        "Unexpected DeepSeek fixture {name} {value}"
    );
    value.to_owned()
}

fn listed(value: &str, allowed: &[&str], name: &str) -> Vec<String> {
    value
        .split(',')
        .map(|item| single(item.trim(), allowed, name))
        .filter(|item| !item.is_empty())
        .collect()
}

fn notification(session: &str, update: Value) {
    emit(json!({
        "jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": session, "update": update}
    }));
}

fn message(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

fn tool_call(session: &str, call: &str, title: &str, cwd: &Path, permission: &str) {
    let path = cwd.join("sample.txt");
    let mut input = match title {
        "write" => json!({
            "file_path": path,
            "content": "fixture-private-command",
            "sandbox_permissions": "workspace-write",
            "justification": "Write the fixture file"
        }),
        "edit" => json!({
            "file_path": path,
            "old_string": "fixture before",
            "new_string": "fixture-private-command",
            "sandbox_permissions": "workspace-write",
            "justification": "Edit the fixture file"
        }),
        "bash" => json!({
            "command": "echo fixture-private-command",
            "description": "Print the fixture text",
            "workdir": cwd,
            "sandbox_permissions": "workspace-write",
            "justification": "Run the fixture command"
        }),
        _ => json!({
            "command": "Write-Output fixture-private-command",
            "description": "Print the fixture text",
            "workdir": cwd,
            "sandbox_permissions": "workspace-write",
            "justification": "Run the fixture command"
        }),
    };
    if title == "bash" && uses_tool_registry() {
        input.as_object_mut().unwrap().remove("description");
    }
    if permission == "full-access" {
        input["sandbox_permissions"] = json!("danger-full-access");
    }
    let update = json!({
        "sessionUpdate": "tool_call", "toolCallId": call, "title": title, "kind": "other",
        "status": "in_progress", "rawInput": input
    });
    notification(session, update);
}

fn tool_result(call: &str, status: &str) -> Value {
    json!({"sessionUpdate": "tool_call_update", "toolCallId": call, "status": status})
}

fn permission_options(permission: &str) -> &'static [(&'static str, &'static str)] {
    match permission {
        "full-access" => &[
            ("allow_once", "danger-full-access"),
            ("reject_once", "reject-once"),
        ],
        "ambiguous" => &[
            ("allow_once", "allow-once"),
            ("allow_once", "allow-once-outside"),
            ("reject_once", "reject-once"),
        ],
        _ => &[("allow_once", "allow-once"), ("reject_once", "reject-once")],
    }
}

fn permission_request(id: usize, session: &str, call: &str, permission: &str) -> Value {
    let options = permission_options(permission)
        .iter()
        .map(|(kind, option)| json!({"kind": kind, "optionId": option}))
        .collect::<Vec<_>>();
    json!({
        "jsonrpc": "2.0", "id": id, "method": "session/request_permission",
        "params": {
            "sessionId": session, "toolCall": {"toolCallId": call},
            "options": options
        }
    })
}

fn approvable(permission: &str) -> Option<&'static str> {
    match permission {
        "" | "multiple" => Some("allow-once"),
        _ => None,
    }
}

fn outcome(result: &Value, permission: &str) -> (&'static str, &'static str) {
    let option = result["optionId"].as_str().unwrap_or_default();
    if result["outcome"] == "cancelled" {
        return ("failed", "cancelled");
    }
    assert_eq!(result["outcome"], "selected");
    let approved = approvable(permission).is_some_and(|allow| allow == option);
    assert!(
        approved || option == "reject-once",
        "Unexpected DeepSeek ACP option {option}"
    );
    if approved {
        ("completed", "allow")
    } else {
        ("failed", "deny")
    }
}

fn select_effort(selection: &[String; 2], value: &str) -> String {
    let current = [selection[0].as_str(), selection[1].as_str()];
    let Some((_, levels)) = reasoning_levels(current) else {
        panic!("Unexpected DeepSeek reasoning effort {value} for {selection:?}")
    };
    assert!(
        levels.contains(&value),
        "Unexpected DeepSeek reasoning effort {value}"
    );
    value.to_owned()
}

fn stream_update(name: &str, current: [&str; 2], effort: Option<&str>) -> Value {
    match name {
        "thought" => json!({
            "sessionUpdate": "agent_thought_chunk",
            "content": {"type": "text", "text": "Thinking about the request"}
        }),
        "message" => message("fixture ready"),
        "config" => json!({
            "sessionUpdate": "config_option_update",
            "configOptions": config_options(current, effort)
        }),
        _ => json!({
            "sessionUpdate": "usage_update",
            "usedTokens": {"input": 120, "output": 30, "total": 150}
        }),
    }
}

pub(super) fn run_acp(path: &str) {
    let discovery = discovery_home("acp-home");
    let patch = patch(path);
    let default = route(&entry(&patch, "agent-default-model")["config"]);
    assert_eq!(route(&entry(&patch, "acp")["config"]), default);
    let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
    let storage = if let Some(home) = &discovery {
        prepare_profile(home, "acp");
        assert_eq!(entry(&patch, "credentials")["config"]["watch"], false);
        for id in ["session-query-sqlite", "session-title-llm"] {
            assert_eq!(entry(&patch, id)["disabled"], true);
        }
        Some(
            [
                ("session-persistence-jsonl", "sessions"),
                ("storage-json", "storages"),
            ]
            .map(|(id, directory)| {
                let root = Path::new(entry(&patch, id)["config"]["root"].as_str().unwrap());
                assert_eq!(root.parent().unwrap().canonicalize().unwrap(), cwd);
                assert_eq!(root.file_name().unwrap(), directory);
                root.to_path_buf()
            }),
        )
    } else {
        if uses_tool_registry() {
            assert!(
                !patch
                    .iter()
                    .any(|entry| entry["id"] == "tool-working-directory")
            );
        } else {
            assert_eq!(entry(&patch, "tool-working-directory")["disabled"], true);
        }
        assert!(!patch.iter().any(|entry| matches!(
            entry["id"].as_str(),
            Some("working-directory" | "working-directory-context")
        )));
        assert_eq!(
            entry(&patch, "sandbox-policy")["config"]["mode"],
            "read-only"
        );
        assert_eq!(entry(&patch, "approval")["config"]["policy"], "ask");
        assert_eq!(
            entry(&patch, "permission")["config"]["defaultPreset"],
            "read-only"
        );
        assert!(
            entry(&patch, "permission")["config"]["presets"]
                .get("danger-full-access")
                .is_none()
        );
        None
    };
    let executable = std::env::current_exe().unwrap();
    let mut trace = match OpenOptions::new()
        .append(true)
        .open(executable.with_extension("acp.jsonl"))
    {
        Ok(file) => Some(file),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => panic!("{error}"),
    };
    let scenario = Scenario::from_env();
    let execution = discovery.is_none();
    let interactive = scenario.enabled || execution;
    let capabilities = scenario.capabilities.unwrap_or_else(|| {
        if execution {
            json!({"sessionCapabilities": {"close": {}, "resume": {}}})
        } else {
            json!({})
        }
    });
    let permission = scenario.permission.as_str();
    let session = "fixture-acp-session";
    let mut expected = "initialize";
    let mut selection = default.map(str::to_owned);
    let mut effort: Option<String> = None;
    let mut turn: Option<Turn> = None;
    let mut optional_close = false;
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let request: Value = serde_json::from_str(&line).unwrap();
        if let Some(trace) = &mut trace {
            writeln!(trace, "{line}").unwrap();
        }
        match request["method"].as_str() {
            None => {
                let Some(active) = turn.as_mut() else {
                    panic!("Unexpected DeepSeek ACP response outside a prompt");
                };
                let index = active
                    .pending
                    .iter()
                    .position(|(id, _)| *id == request["id"])
                    .unwrap_or_else(|| panic!("Unexpected ACP outcome {}", request["id"]));
                let (_, call) = active.pending.remove(index);
                let (status, word) = outcome(&request["result"]["outcome"], permission);
                if word == "allow" {
                    match scenario.result.as_str() {
                        "invalid-frame" => {
                            emit(json!({"jsonrpc": "1.0", "id": 999}));
                            return;
                        }
                        "eof" => return,
                        "crash" => std::process::exit(7),
                        _ => {}
                    }
                }
                if !matches!(scenario.result.as_str(), "missing-update" | "on-cancel")
                    && !active.cancelled
                {
                    notification(session, tool_result(call, status));
                }
                active.outcomes.push(word);
            }
            Some("session/cancel") if interactive => {
                assert_eq!(request["params"]["sessionId"], session);
                if let Some(active) = &mut turn {
                    match scenario.cancel.as_str() {
                        "slow" => std::thread::sleep(Duration::from_millis(3500)),
                        "stall" => std::thread::sleep(Duration::from_secs(30)),
                        _ => {}
                    }
                    if scenario.result == "on-cancel" && active.outcomes.contains(&"allow") {
                        notification(session, tool_result("call-1", "failed"));
                    }
                    active.cancelled = true;
                }
            }
            Some(method) => {
                assert_eq!(request["jsonrpc"], "2.0");
                let id = &request["id"];
                assert!(id.is_number());
                let params = &request["params"];
                let configured = expected == "session/set_config_option";
                assert!(
                    method == expected
                        || configured && method == "session/close"
                        || interactive && configured && method == "session/prompt"
                        || interactive && expected == "session/new" && method == "session/resume",
                    "Unexpected ACP method {method} while expecting {expected}"
                );
                let response = match method {
                    "initialize" => {
                        assert_eq!(params["protocolVersion"], 1);
                        expected = "session/new";
                        Some(json!({"protocolVersion": 1, "agentCapabilities": capabilities}))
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
                        if let Some(storage) = &storage {
                            for directory in storage {
                                fs::create_dir(directory).unwrap();
                                fs::write(directory.join(session), "").unwrap();
                            }
                        }
                        expected = "session/set_config_option";
                        let options = config_options(default, None);
                        Some(json!({"sessionId": session, "configOptions": options}))
                    }
                    "session/resume" => {
                        assert_eq!(params["sessionId"], session);
                        assert_eq!(
                            Path::new(params["cwd"].as_str().unwrap())
                                .canonicalize()
                                .unwrap(),
                            cwd
                        );
                        assert_eq!(params["mcpServers"], json!([]));
                        let flags = &scenario.resume;
                        if flags.iter().any(|flag| flag == "not-found") {
                            expected = "session/close";
                            optional_close = true;
                            emit(json!({"jsonrpc": "2.0", "id": id, "error": {
                                "code": -32002, "message": format!("Session not found: {session}")
                            }}));
                            None
                        } else if execution && !scenario.enabled {
                            expected = "session/set_config_option";
                            Some(json!({"configOptions": config_options(default, None)}))
                        } else {
                            let mut result = json!({});
                            if !flags.iter().any(|flag| flag == "no-session-id") {
                                result["sessionId"] = json!(session);
                            }
                            if flags.iter().any(|flag| flag == "config-options") {
                                result["configOptions"] = config_options(default, None);
                            }
                            expected = "session/set_config_option";
                            Some(result)
                        }
                    }
                    "session/set_config_option" => {
                        assert_eq!(params["sessionId"], session);
                        let value = params["value"].as_str().unwrap();
                        match params["configId"].as_str().unwrap() {
                            "model" => {
                                selection = serde_json::from_str(value).unwrap();
                                effort = None;
                            }
                            "reasoning_effort" if interactive => {
                                effort = Some(select_effort(&selection, value));
                            }
                            other => panic!("Unexpected DeepSeek ACP config {other}"),
                        }
                        let current = [selection[0].as_str(), selection[1].as_str()];
                        if interactive {
                            expected = "session/set_config_option";
                        } else {
                            expected = "session/close";
                        }
                        let options = config_options(current, effort.as_deref());
                        Some(json!({"configOptions": options}))
                    }
                    "session/prompt" => {
                        assert_eq!(params["sessionId"], session);
                        assert_eq!(params["prompt"][0]["type"], "text");
                        assert!(turn.is_none(), "Unexpected second DeepSeek ACP prompt");
                        let title = match scenario.tool.as_str() {
                            "" => "write",
                            title => title,
                        };
                        turn = Some(Turn {
                            id: id.clone(),
                            stop: scenario.turn.clone(),
                            ..Default::default()
                        });
                        let active = turn.as_mut().unwrap();
                        let current = [selection[0].as_str(), selection[1].as_str()];
                        for name in &scenario.stream {
                            let update = stream_update(name, current, effort.as_deref());
                            notification(session, update);
                        }
                        let prompt_text = params["prompt"][0]["text"].as_str().unwrap_or_default();
                        if !scenario.tool.is_empty()
                            || !scenario.permission.is_empty()
                            || (execution && !scenario.enabled && prompt_text.contains("review"))
                        {
                            let mut calls = vec!["call-1"];
                            if scenario.permission == "multiple" {
                                calls.push("call-2");
                            }
                            for call in &calls {
                                tool_call(session, call, title, &cwd, permission);
                            }
                            for call in &calls {
                                active.request(session, call, permission);
                            }
                        } else if execution && !scenario.enabled {
                            notification(session, message(prompt_text));
                        }
                        None
                    }
                    "session/close" => {
                        assert_eq!(params["sessionId"], session);
                        expected = "EOF";
                        if scenario.close_failure {
                            emit(json!({"jsonrpc": "2.0", "id": id, "error": {
                                "code": -32603,
                                "message": "fixture ACP session close failed: fixture-private-command",
                                "data": {"detail": "fixture-private-rpc-detail"}
                            }}));
                            None
                        } else {
                            Some(json!({}))
                        }
                    }
                    _ => panic!("Unexpected DeepSeek ACP method {method}"),
                };
                if let Some(result) = response {
                    emit(json!({"jsonrpc": "2.0", "id": id, "result": result}));
                }
            }
        }
        if let Some(active) = turn.take_if(|active| active.ready()) {
            let stop = if active.cancelled {
                "cancelled"
            } else {
                active.stop.as_str()
            };
            if !active.cancelled && !active.outcomes.is_empty() {
                notification(session, message(&active.outcomes.join(" ")));
            }
            emit(json!({"jsonrpc": "2.0", "id": active.id, "result": {"stopReason": stop}}));
            expected = "session/close";
            optional_close |= stop != "end_turn";
        }
    }
    assert!(
        expected == "EOF" || optional_close,
        "Unexpected DeepSeek ACP end while expecting {expected}"
    );
}
