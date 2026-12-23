#![cfg(target_os = "macos")]

use std::{fs, net::Ipv4Addr, path::Path, process::Stdio, time::Duration};

use pivor_client::ServiceClient;
use pivor_core::{
    ApprovalDecision, ApprovalResponse, CliId, DiscoverExecutablesRequest, ExecutableDiscoveryMode,
    PermissionMode, ResumeTaskRequest, StartTaskRequest, TaskRecord, TaskState, WaitTaskRequest,
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    process::Command,
    time::{Instant, sleep, timeout},
};

const VERSION: &str = "0.18.4";
const ENTRY: &str = "/Applications/ZCode.app/Contents/Resources/glm/zcode.cjs";
const BUILTIN: &str =
    "/Applications/ZCode.app/Contents/Resources/config/provider/zcode-builtin.json";
const TIMEOUT_SECS: u32 = 20;
const TIMEOUT: Duration = Duration::from_secs(TIMEOUT_SECS as u64);
const REANNOUNCE_WINDOW: Duration = Duration::from_millis(2200);
const MODEL: &str = "mock-model";
const OVERRIDE: &str = "GLM-5.4";
const CONTENT: &str = "pivor-probe\n";
const REPLY: &str = "mock answer";
const APPROVE: &str = "Approve a write";
const DENY: &str = "Deny a write";
const CANCEL: &str = "Cancel a write";
const PLAN: &str = "Resume read-only";
const BASH: &str = "Approve a Bash command";
const MODEL_PROMPT: &str = "Use the explicit model";

enum Reply {
    Tool(&'static str, Value),
    PlanWrite(Value),
    AfterTool,
    Text,
}

async fn serve_model_step(
    stream: TcpStream,
    index: usize,
    prompt: &str,
    model: &str,
    reply: Reply,
) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    assert_eq!(line.trim_end(), "POST /v1/chat/completions HTTP/1.1");
    let mut length = None;
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = Some(value.trim().parse::<usize>().unwrap());
        }
    }
    let mut body = vec![0; length.unwrap()];
    reader.read_exact(&mut body).await.unwrap();
    let request: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(request["model"], model, "model request {index}");
    assert_eq!(request["stream"], true);
    let messages = request["messages"].as_array().unwrap();
    let has_user_prompt = |prompt: &str| {
        messages.iter().any(|message| {
            message["role"] == "user" && message["content"].to_string().contains(prompt)
        })
    };
    assert!(
        has_user_prompt(prompt),
        "model request {index} did not include {prompt:?}"
    );
    let advertises = |name: &str| {
        request["tools"]
            .as_array()
            .is_some_and(|tools| tools.iter().any(|tool| tool["function"]["name"] == name))
    };
    let tool_call = |name, input: Value| {
        json!({"tool_calls":[{
            "index":0,"id":format!("call_mock_{index}"),"type":"function",
            "function":{"name":name,"arguments":input.to_string()}
        }]})
    };
    let (delta, finish) = match reply {
        Reply::Tool(name, input) => {
            assert!(advertises(name), "model request {index} omitted {name}");
            (tool_call(name, input), "tool_calls")
        }
        Reply::PlanWrite(input) => {
            assert!(
                has_user_prompt(APPROVE),
                "resumed model request lost history"
            );
            for tool in ["Write", "Edit", "Bash"] {
                assert!(!advertises(tool), "read-only resume advertised {tool}");
            }
            (tool_call("Write", input), "tool_calls")
        }
        Reply::AfterTool => {
            let call = format!("call_mock_{}", index - 1);
            assert!(
                messages.iter().any(|message| {
                    message["role"] == "tool" && message["tool_call_id"] == call
                }),
                "model request {index} is missing the result for {call}"
            );
            (json!({"content":REPLY}), "stop")
        }
        Reply::Text => (json!({"content":REPLY}), "stop"),
    };
    let mut body = String::new();
    for (delta, finish) in [
        (json!({"role":"assistant"}), None),
        (delta, None),
        (json!({}), Some(finish)),
    ] {
        let frame = json!({
            "id":format!("mock_{index}"),"object":"chat.completion.chunk","created":1,"model":model,
            "choices":[{"index":0,"delta":delta,"finish_reason":finish}]
        });
        body.push_str(&format!("data: {frame}\n\n"));
    }
    body.push_str("data: [DONE]\n\n");
    reader.into_inner().write_all(format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    ).as_bytes()).await.unwrap();
}

async fn start(
    client: &ServiceClient,
    cwd: &Path,
    prompt: &str,
    permission: PermissionMode,
    model: Option<&str>,
) -> TaskRecord {
    let request: StartTaskRequest = serde_json::from_value(json!({
        "cli_id":"zcode","cwd":cwd,"prompt":prompt,"worktree":false,
        "permission":permission,"timeout_secs":TIMEOUT_SECS,"model":model
    }))
    .unwrap();
    client.start(&request).await.unwrap()
}

async fn resume(
    client: &ServiceClient,
    previous: &TaskRecord,
    prompt: &str,
    permission: PermissionMode,
) -> TaskRecord {
    let request: ResumeTaskRequest = serde_json::from_value(json!({
        "task_id":previous.id,"prompt":prompt,"permission":permission,"timeout_secs":TIMEOUT_SECS
    }))
    .unwrap();
    client.resume(&request).await.unwrap()
}

async fn wait(client: &ServiceClient, task: &TaskRecord, state: TaskState) -> TaskRecord {
    let result = client
        .wait(&WaitTaskRequest {
            task_id: task.id.clone(),
            timeout_secs: Some(TIMEOUT_SECS),
        })
        .await
        .unwrap();
    assert_eq!(result.state, state, "{}: {:?}", task.prompt, result.error);
    if state == TaskState::Succeeded {
        assert_eq!(result.output, REPLY);
    }
    result
}

fn approval_id(task: &TaskRecord, tool: &str, path: &Path) -> String {
    assert_eq!(task.approvals.len(), 1);
    let approval = task.pending_approval().unwrap();
    let detail = approval.detail.as_deref().unwrap();
    assert!(detail.starts_with(&format!("{tool}\n")), "{detail}");
    assert!(detail.contains(path.to_str().unwrap()), "{detail}");
    assert!(!path.try_exists().unwrap());
    approval.request_id.clone()
}

async fn answer(
    client: &ServiceClient,
    task: &TaskRecord,
    request_id: String,
    decision: ApprovalDecision,
) -> TaskRecord {
    let response = ApprovalResponse {
        request_id,
        decision,
    };
    client.answer_approval(&task.id, &response).await.unwrap();
    let finished = wait(client, task, TaskState::Succeeded).await;
    assert_eq!(finished.approvals.len(), 1);
    assert_eq!(finished.approvals[0].request_id, response.request_id);
    assert_eq!(finished.approvals[0].decision, Some(decision));
    finished
}

#[tokio::test]
#[ignore = "requires ZCode.app with CLI 0.18.4 at /Applications/ZCode.app"]
async fn production_zcode_approval_over_loopback() {
    assert!(Path::new(ENTRY).is_file(), "missing {ENTRY}");
    let root = tempfile::Builder::new()
        .prefix("pivor-zcode-")
        .tempdir_in("/tmp")
        .unwrap();
    let root_path = root.path().canonicalize().unwrap();
    let cwd = root_path.join("work");
    let home = root_path.join("home");
    let profile = root_path.join("zcode");
    let data = root_path.join("pivor");
    for dir in [&cwd, &home, &profile] {
        fs::create_dir(dir).unwrap();
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let builtin = root_path.join("builtin.json");
    let mut catalog: Value = serde_json::from_slice(&fs::read(BUILTIN).unwrap()).unwrap();
    catalog["config"]["providerConfigRules"]["providerRules"] = json!([]);
    fs::write(&builtin, catalog.to_string()).unwrap();
    let providers = root_path.join("providers.json");
    fs::write(&providers, json!({"schemaVersion":1,"config":{
        "providerConfigRules":{"providerRules":[{"providerId":"mock","providerName":"Mock","enabled":true,"config":{
            "group":"standard-personal","access":{"type":"api-key","apiKey":"mock-token"},
            "api":{"type":"openai-chat-completions","baseUrl":format!("http://{}/v1", listener.local_addr().unwrap())},
            "personalModelIds":[MODEL,OVERRIDE]
        }}]},
        "modelConfigRules":{"providerModelRules":[],"manualProviderModelRules":[]},
        "defaultModelSelection":{"providerId":"mock","modelId":MODEL}
    }}).to_string()).unwrap();

    let mut service = Command::new(env!("CARGO_BIN_EXE_pivor"))
        .args(["--data-dir", data.to_str().unwrap(), "serve"])
        .current_dir(&cwd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("HOME", &home)
        .env("PIVOR_CLIENT_HOME", &home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("TMPDIR", &root_path)
        .env("ZCODE_DATA_BASE_DIR", &profile)
        .env("ZCODE_BUILTIN_PROVIDER_CONFIG_FILE", &builtin)
        .env("ZCODE_PERSONAL_PROVIDER_CONFIG_FILE", &providers)
        .env("ZCODE_ENDPOINT_ORIGIN", "http://127.0.0.1:1")
        .env("HTTP_PROXY", "http://127.0.0.1:1")
        .env("HTTPS_PROXY", "http://127.0.0.1:1")
        .env("ALL_PROXY", "http://127.0.0.1:1")
        .env("NO_PROXY", "127.0.0.1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let client = timeout(TIMEOUT, async {
        loop {
            assert!(
                service.try_wait().unwrap().is_none(),
                "Pivor exited during startup"
            );
            if let Ok(client) = ServiceClient::discover(&data).await {
                break client;
            }
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("Pivor startup timed out");
    let cli = client
        .discover_executables(&DiscoverExecutablesRequest {
            cli_id: CliId::Zcode,
            executable: ENTRY.into(),
            mode: ExecutableDiscoveryMode::Check,
        })
        .await
        .unwrap();
    assert!(
        cli.candidates.iter().any(|candidate| {
            candidate.path == ENTRY
                && candidate
                    .version
                    .as_deref()
                    .is_some_and(|version| version.split_whitespace().any(|part| part == VERSION))
        }),
        "expected ZCode CLI {VERSION}: {:?}",
        cli.candidates
    );
    let mut settings = client.settings().await.unwrap();
    for cli in &mut settings.clis {
        cli.enabled = cli.id == CliId::Zcode;
        if cli.enabled {
            cli.executable = ENTRY.into();
            cli.interactive_approval = true;
            cli.permission = PermissionMode::AllowEdits;
        }
    }
    client.save_settings(&settings).await.unwrap();

    let allow = cwd.join("allow.txt");
    let deny = cwd.join("deny.txt");
    let cancel = cwd.join("cancel.txt");
    let plan = cwd.join("plan.txt");
    let bash = cwd.join("command.txt");
    let write_input = |path: &Path| json!({"file_path":path,"content":CONTENT});
    let write = |path| Reply::Tool("Write", write_input(path));
    let steps = [
        (APPROVE, MODEL, write(&allow)),
        (APPROVE, MODEL, Reply::AfterTool),
        (DENY, MODEL, write(&deny)),
        (DENY, MODEL, Reply::AfterTool),
        (CANCEL, MODEL, write(&cancel)),
        (PLAN, MODEL, Reply::PlanWrite(write_input(&plan))),
        (PLAN, MODEL, Reply::AfterTool),
        (
            BASH,
            MODEL,
            Reply::Tool(
                "Bash",
                json!({
                    "command":format!("/usr/bin/touch {}", bash.display()),"description":"Create a test file"
                }),
            ),
        ),
        (BASH, MODEL, Reply::AfterTool),
        (MODEL_PROMPT, OVERRIDE, Reply::Text),
    ];
    let model = tokio::spawn(async move {
        for (index, (prompt, model, reply)) in steps.into_iter().enumerate() {
            timeout(TIMEOUT, async {
                let (stream, _) = listener.accept().await.unwrap();
                serve_model_step(stream, index, prompt, model, reply).await;
            })
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for model request {index}: {prompt}"));
        }
    });

    let edit = PermissionMode::AllowEdits;
    let approved = start(&client, &cwd, APPROVE, edit, None).await;
    let waiting = wait(&client, &approved, TaskState::WaitingInput).await;
    let request_id = approval_id(&waiting, "Write", &allow);
    let reannounce = Instant::now() + REANNOUNCE_WINDOW;
    while Instant::now() < reannounce {
        sleep(Duration::from_millis(100)).await;
        let waiting = client.task(&approved.id).await.unwrap();
        assert_eq!(approval_id(&waiting, "Write", &allow), request_id);
    }
    let approved = answer(
        &client,
        &approved,
        request_id,
        ApprovalDecision::ApproveOnce,
    )
    .await;
    assert_eq!(fs::read_to_string(&allow).unwrap(), CONTENT);
    assert!(approved.provider_session_id.is_some());

    let denied = resume(&client, &approved, DENY, edit).await;
    let waiting = wait(&client, &denied, TaskState::WaitingInput).await;
    let denied = answer(
        &client,
        &denied,
        approval_id(&waiting, "Write", &deny),
        ApprovalDecision::Deny,
    )
    .await;
    assert_eq!(denied.provider_session_id, approved.provider_session_id);
    assert!(!deny.try_exists().unwrap());

    let cancelled = start(&client, &cwd, CANCEL, edit, None).await;
    let waiting = wait(&client, &cancelled, TaskState::WaitingInput).await;
    approval_id(&waiting, "Write", &cancel);
    client.cancel(&cancelled.id).await.unwrap();
    wait(&client, &cancelled, TaskState::Cancelled).await;
    assert!(!cancel.try_exists().unwrap());

    let read_only = PermissionMode::ReadOnly;
    let resumed = resume(&client, &denied, PLAN, read_only).await;
    let resumed = wait(&client, &resumed, TaskState::Succeeded).await;
    assert_ne!(resumed.id, approved.id);
    assert_eq!(resumed.session_id, approved.session_id);
    assert_eq!(resumed.provider_session_id, approved.provider_session_id);
    assert!(resumed.approvals.is_empty());
    assert!(!plan.try_exists().unwrap());

    let command = start(&client, &cwd, BASH, edit, None).await;
    let waiting = wait(&client, &command, TaskState::WaitingInput).await;
    answer(
        &client,
        &command,
        approval_id(&waiting, "Bash", &bash),
        ApprovalDecision::ApproveOnce,
    )
    .await;
    assert!(bash.is_file());

    let overridden = start(&client, &cwd, MODEL_PROMPT, read_only, Some(OVERRIDE)).await;
    let overridden = wait(&client, &overridden, TaskState::Succeeded).await;
    assert_eq!(overridden.resolved_model.as_deref(), Some(OVERRIDE));
    model.await.unwrap();
    client.shutdown().await.unwrap();
    assert!(
        timeout(TIMEOUT, service.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
}
