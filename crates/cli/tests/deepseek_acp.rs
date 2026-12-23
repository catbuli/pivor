#![cfg(unix)]

use std::{
    env, fs,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use pivor_client::ServiceClient;
use pivor_core::{
    ApprovalDecision, ApprovalResponse, CliId, CliModelsRequest, PermissionMode, ResumeTaskRequest,
    StartTaskRequest, StopServiceRequest, TaskRecord, TaskState, WaitTaskRequest,
};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines},
    net::{TcpListener, TcpStream},
    process::{Child, ChildStdin, ChildStdout, Command},
    task::JoinHandle,
    time::{sleep, timeout},
};

const TIMEOUT: Duration = Duration::from_secs(20);
const MODEL: &str = "b01-model";
const PROVIDER: &str = "b01-local";
const REPLY: &str = "B01 mock reply";
const JUSTIFICATION: &str = "Write the isolated acceptance fixture.";
const EXECUTOR_VERSION: &str = "0.2.2-rc.5";
const REGISTRY_VERSION: &str = "0.3.0-rc.4";

struct ModelStep {
    block: Value,
    expected_history: Vec<&'static str>,
    omitted_tool: Option<&'static str>,
    review_target: Option<PathBuf>,
}

impl ModelStep {
    fn text() -> Self {
        Self {
            block: json!({"type":"text","text":REPLY}),
            expected_history: vec![],
            omitted_tool: None,
            review_target: None,
        }
    }

    fn tool(id: &str, name: &str, input: &Value) -> Self {
        Self {
            block: json!({"type":"tool_use","id":id,"name":name,"input":input}),
            expected_history: vec![],
            omitted_tool: None,
            review_target: None,
        }
    }

    fn review(target: &Path, decision: Value) -> Self {
        Self {
            block: json!({"type":"text","text":decision.to_string()}),
            review_target: Some(target.to_owned()),
            ..Self::text()
        }
    }

    fn after(mut self, history: &[&'static str]) -> Self {
        self.expected_history.extend_from_slice(history);
        self
    }

    fn without_tool(mut self, tool: &'static str) -> Self {
        self.omitted_tool = Some(tool);
        self
    }
}

struct Mock {
    url: String,
    server: JoinHandle<()>,
}

impl Mock {
    async fn start(steps: Vec<ModelStep>) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            for (index, step) in steps.into_iter().enumerate() {
                timeout(TIMEOUT, async {
                    let (stream, _) = listener.accept().await.unwrap();
                    serve_model_step(stream, index, step).await;
                })
                .await
                .unwrap_or_else(|_| panic!("timed out waiting for model request {index}"));
            }
        });
        Self { url, server }
    }

    async fn verify(&mut self) {
        timeout(TIMEOUT, &mut self.server).await.unwrap().unwrap();
    }
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn serve_model_step(stream: TcpStream, index: usize, step: ModelStep) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    assert_eq!(line.trim_end(), "POST /v1/messages?beta=true HTTP/1.1");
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
    assert_eq!(request["model"], MODEL);
    assert_eq!(request["stream"], true);
    if let Some(target) = step.review_target {
        assert!(
            request["system"]
                .to_string()
                .contains("final authorization reviewer"),
            "model request {index} was not a native review"
        );
        let pending = request["messages"].as_array().unwrap().last().unwrap();
        let call: Value =
            serde_json::from_str(pending["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(call["kind"], "tool-call");
        assert_eq!(call["name"], "write");
        let arguments: Value = serde_json::from_str(call["arguments"].as_str().unwrap()).unwrap();
        assert_eq!(arguments, write_input(target));
    }
    if let Some(omitted) = step.omitted_tool {
        assert!(
            request["tools"]
                .as_array()
                .unwrap()
                .iter()
                .all(|tool| tool["name"] != omitted),
            "tool {omitted} was advertised"
        );
    }
    let messages = request["messages"].to_string();
    for marker in step.expected_history {
        assert!(
            messages.contains(marker),
            "model request {index} missing {marker:?}: {messages}"
        );
    }

    let mut frames = vec![json!({
        "type":"message_start",
        "message":{
            "id":format!("msg_b01_{index}"),"type":"message","role":"assistant",
            "model":MODEL,"content":[],"stop_reason":null,"stop_sequence":null,
            "usage":{"input_tokens":20,"output_tokens":0}
        }
    })];
    let stop_reason = if step.block["type"] == "tool_use" {
        let name = &step.block["name"];
        assert!(
            request["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["name"] == *name),
            "tool {name} was not advertised"
        );
        frames.extend([
            json!({"type":"content_block_start","index":0,"content_block":{
                "type":"tool_use","id":step.block["id"],"name":name,"input":{}
            }}),
            json!({"type":"content_block_delta","index":0,"delta":{
                "type":"input_json_delta","partial_json":step.block["input"].to_string()
            }}),
        ]);
        "tool_use"
    } else {
        frames.extend([
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":step.block["text"]}}),
        ]);
        "end_turn"
    };
    frames.extend([
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"message_delta","delta":{"stop_reason":stop_reason,"stop_sequence":null},"usage":{"output_tokens":5}}),
        json!({"type":"message_stop"}),
    ]);
    let body: String = frames
        .into_iter()
        .map(|frame| {
            format!(
                "event: {}\ndata: {frame}\n\n",
                frame["type"].as_str().unwrap()
            )
        })
        .collect();
    let mut stream = reader.into_inner();
    stream.write_all(format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    ).as_bytes()).await.unwrap();
}

struct Fixture {
    root: TempDir,
    cwd: PathBuf,
    sessions: PathBuf,
    model_patch: PathBuf,
    acp_patch: PathBuf,
    headless_patch: PathBuf,
    version: String,
}

impl Fixture {
    async fn new(mock: &Mock) -> Self {
        let fixture = Self::in_directory(tempfile::tempdir().unwrap()).await;
        fixture.configure_model(mock).await;
        fixture
    }

    async fn in_directory(root: TempDir) -> Self {
        let path = root.path().canonicalize().unwrap();
        for directory in [
            "workspace",
            "home",
            "dsh",
            "tmp",
            "outside",
            "dsh/profiles/web",
        ] {
            fs::create_dir_all(path.join(directory)).unwrap();
        }
        let mut fixture = Self {
            root,
            cwd: path.join("workspace"),
            sessions: path.join("sessions"),
            model_patch: path.join("model.yml"),
            acp_patch: path.join("acp.yml"),
            headless_patch: path.join("headless.yml"),
            version: String::new(),
        };
        let version = fixture.output(fixture.command().arg("--version")).await;
        assert!(
            matches!(version.trim(), EXECUTOR_VERSION | REGISTRY_VERSION),
            "expected dsh {EXECUTOR_VERSION} or {REGISTRY_VERSION}, got {version}"
        );
        fixture.version = version.trim().to_owned();
        fixture
    }

    async fn configure_model(&self, mock: &Mock) {
        let path = self.root.path();
        fs::write(
            path.join("dsh/cordis.patch.yml"),
            "- id: session-title-llm\n  disabled: true\n",
        )
        .unwrap();
        let web_patch = path.join("dsh/profiles/web/cordis.patch.yml");
        fs::write(
            &web_patch,
            format!(
                r#"- id: llm-pi-ai
  config:
    providers:
      {PROVIDER}:
        api: anthropic-messages
        baseURL: {url}
        apiKeyEnv: PIVOR_B01_MOCK_KEY
        models:
          - id: {MODEL}
            contextWindow: 65536
            maxTokens: 4096
- id: agent-default-model
  config:
    provider: {PROVIDER}
    model: {MODEL}
"#,
                url = mock.url
            ),
        )
        .unwrap();
        let web = self
            .output(self.command().args(["--profile", "web", "--dump-config"]))
            .await;
        let model_patch = format!(
            "{}\n{}\n",
            exported_entry(&web, "llm-pi-ai"),
            exported_entry(&web, "agent-default-model"),
        );
        assert!(model_patch.contains(&mock.url));
        assert!(model_patch.contains(MODEL));
        fs::write(&self.model_patch, model_patch).unwrap();

        let persistence = format!(
            r#"- id: session-persistence-jsonl
  config:
    root: {root}
    compression: none
- id: storage-json
  config:
    root: {storage}
- id: session-title-llm
  disabled: true
"#,
            root = json!(self.sessions),
            storage = json!(path.join("storages"))
        );
        fs::write(&self.headless_patch, &persistence).unwrap();
        fs::write(
            &self.acp_patch,
            format!(
                r#"{persistence}- id: acp
  config:
    provider: {PROVIDER}
    model: {MODEL}
- id: sandbox-policy
  config:
    mode: read-only
    additionalWritableRoots: []
- id: approval
  config:
    policy: ask
{permission}
    defaultPreset: read-only
"#,
                permission = exported_entry(&web, "permission")
            ),
        )
        .unwrap();
    }

    fn command(&self) -> Command {
        self.isolated_command("dsh")
    }

    fn isolated_command(&self, program: &str) -> Command {
        let root = self.root.path();
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("PATH", env::var_os("PATH").unwrap())
            .env("HOME", root.join("home"))
            .env("DSH_HOME", root.join("dsh"))
            .env("DSH_AGENTS_HOME", root.join("dsh-agents"))
            .env("TMPDIR", root.join("tmp"))
            .env("XDG_CONFIG_HOME", root.join("home/config"))
            .env("XDG_DATA_HOME", root.join("home/data"))
            .env("XDG_CACHE_HOME", root.join("home/cache"))
            .env("XDG_STATE_HOME", root.join("home/state"))
            .env("DSH_TELEMETRY_DISABLED", "1")
            .env("PIVOR_B01_MOCK_KEY", "b01-local-fixture")
            .current_dir(&self.cwd)
            .kill_on_drop(true);
        command
    }

    fn profile(&self, profile: &str, overlay: &Path) -> Command {
        let mut command = self.command();
        command
            .args(["--profile", profile, "--patch"])
            .arg(&self.model_patch)
            .arg("--patch")
            .arg(overlay);
        command
    }

    async fn output(&self, command: &mut Command) -> String {
        let output = timeout(TIMEOUT, command.output()).await.unwrap().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{}\n{stderr}", output.status);
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert_clean_startup(&stderr);
        stdout
    }

    async fn acp(&self) -> Acp {
        let mut acp = Acp::start(self.profile("acp", &self.acp_patch));
        let result = acp
            .call(
                "initialize",
                json!({"protocolVersion":1,"clientCapabilities":{}}),
            )
            .await;
        assert_eq!(result["protocolVersion"], 1);
        assert_eq!(
            result["agentCapabilities"]["sessionCapabilities"],
            json!({"close":{},"list":{},"resume":{}})
        );
        acp
    }

    async fn headless(
        &self,
        shared_store: bool,
        existing: Option<&str>,
        permission: &[&str],
        prompt: &str,
    ) -> std::process::Output {
        let mut command = self.command();
        command
            .args(["--profile", "headless", "--patch"])
            .arg(&self.model_patch);
        if shared_store {
            command.arg("--patch").arg(&self.headless_patch);
        }
        if let Some(id) = existing {
            command.args(["--session-id", id]);
        }
        command.args(permission).args(["--json", prompt]);
        timeout(TIMEOUT, command.output()).await.unwrap().unwrap()
    }

    fn persisted(&self, session: &str) -> String {
        let mut paths = vec![self.sessions.clone()];
        while let Some(directory) = paths.pop() {
            for entry in fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    paths.push(path);
                } else if path
                    .extension()
                    .is_some_and(|extension| extension == "jsonl")
                    && path.parent().unwrap().ends_with(session)
                {
                    return fs::read_to_string(path).unwrap();
                }
            }
        }
        panic!(
            "session {session} missing under {}",
            self.sessions.display()
        );
    }
}

fn exported_entry<'a>(profile: &'a str, id: &str) -> &'a str {
    let prefix = format!("- id: {id}\n");
    let start = profile.find(&prefix).unwrap();
    let tail = &profile[start + prefix.len()..];
    let end = tail
        .find("\n- ")
        .unwrap_or(tail.len())
        .min(tail.find("\n# ").unwrap_or(tail.len()));
    &profile[start..start + prefix.len() + end]
}

struct Acp {
    child: Child,
    input: Option<ChildStdin>,
    output: Lines<BufReader<ChildStdout>>,
    stderr: JoinHandle<String>,
    next_id: u64,
}

impl Acp {
    fn start(mut command: Command) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take();
        let output = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut stderr = child.stderr.take().unwrap();
        let stderr = tokio::spawn(async move {
            let mut text = String::new();
            stderr.read_to_string(&mut text).await.unwrap();
            text
        });
        Self {
            child,
            input,
            output,
            stderr,
            next_id: 0,
        }
    }

    async fn send(&mut self, message: Value) {
        let input = self.input.as_mut().unwrap();
        input
            .write_all(format!("{message}\n").as_bytes())
            .await
            .unwrap();
    }

    async fn request(&mut self, method: &str, params: Value) -> u64 {
        self.next_id += 1;
        self.send(json!({"jsonrpc":"2.0","id":self.next_id,"method":method,"params":params}))
            .await;
        self.next_id
    }

    async fn next(&mut self) -> Value {
        let line = timeout(TIMEOUT, self.output.next_line())
            .await
            .expect("ACP response timeout")
            .unwrap();
        let line = match line {
            Some(line) => line,
            None => panic!("ACP stdout closed: {}", (&mut self.stderr).await.unwrap()),
        };
        let message: Value =
            serde_json::from_str(&line).unwrap_or_else(|_| panic!("invalid ACP frame: {line}"));
        assert_eq!(message["jsonrpc"], "2.0");
        if message["params"]["update"]["sessionUpdate"] != "usage_update" {
            println!("ACP <- {message}");
        }
        message
    }

    async fn receive(&mut self, id: u64) -> (Value, Vec<Value>) {
        timeout(TIMEOUT, async {
            let mut updates = Vec::new();
            loop {
                let message = self.next().await;
                if message["id"] == id && message.get("method").is_none() {
                    return (message, updates);
                }
                assert_eq!(
                    message["method"], "session/update",
                    "unexpected ACP frame: {message}"
                );
                updates.push(message["params"].clone());
            }
        })
        .await
        .expect("ACP result timeout")
    }

    async fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.request(method, params).await;
        result(self.receive(id).await.0)
    }

    async fn new_session(&mut self, fixture: &Fixture) -> String {
        let response = self
            .call("session/new", json!({"cwd":fixture.cwd,"mcpServers":[]}))
            .await;
        assert_model(&response);
        response["sessionId"].as_str().unwrap().to_owned()
    }

    async fn resume(&mut self, fixture: &Fixture, session: &str) {
        let response = self
            .call(
                "session/resume",
                json!({"sessionId":session,"cwd":fixture.cwd,"mcpServers":[]}),
            )
            .await;
        assert_model(&response);
        assert_eq!(response.as_object().unwrap().len(), 1, "{response}");
    }

    async fn prompt(&mut self, session: &str, text: &str) -> u64 {
        self.request(
            "session/prompt",
            json!({"sessionId":session,"prompt":[{"type":"text","text":text}]}),
        )
        .await
    }

    async fn permission(&mut self, session: &str, id: &str, tool: &str, input: &Value) -> Value {
        timeout(TIMEOUT, async {
            let mut tool_update = false;
            loop {
                let message = self.next().await;
                if message["method"] == "session/request_permission" {
                    assert!(tool_update, "approval preceded the tool_call event");
                    assert_eq!(
                        message["params"],
                        json!({
                            "sessionId":session,"toolCall":{"toolCallId":id},"options":[
                                {"optionId":"allow-once","name":"Allow once","kind":"allow_once"},
                                {"optionId":"reject-once","name":"Reject","kind":"reject_once"}
                            ]
                        })
                    );
                    assert!(message["id"].is_number() || message["id"].is_string());
                    return message["id"].clone();
                }
                assert_eq!(message["method"], "session/update", "{message}");
                let update = &message["params"]["update"];
                if update["toolCallId"] == id {
                    assert!(!tool_update, "{message}");
                    assert_eq!(message["params"]["sessionId"], session);
                    assert_eq!(*update, tool_call(id, tool, input));
                    tool_update = true;
                }
            }
        })
        .await
        .expect("ACP permission timeout")
    }

    async fn decide(&mut self, request_id: Value, choice: &str) {
        self.answer(request_id, json!({"outcome":"selected","optionId":choice}))
            .await;
    }

    async fn answer(&mut self, request_id: Value, outcome: Value) {
        self.send(json!({"jsonrpc":"2.0","id":request_id,"result":{"outcome":outcome}}))
            .await;
    }

    async fn cancel(&mut self, session: &str) {
        self.send(
            json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":session}}),
        )
        .await;
    }

    async fn finish_prompt(&mut self, id: u64, stop_reason: &str) -> Vec<Value> {
        let (response, updates) = self.receive(id).await;
        assert_eq!(result(response), json!({"stopReason":stop_reason}));
        updates
    }

    async fn close(&mut self, session: &str) {
        assert_eq!(
            self.call("session/close", json!({"sessionId":session}))
                .await,
            json!({})
        );
    }

    async fn exit(mut self) {
        let pid = self.child.id().unwrap();
        drop(self.input.take());
        let status = timeout(TIMEOUT, self.child.wait())
            .await
            .expect("DSH did not exit after stdin EOF")
            .unwrap();
        let stderr = self.stderr.await.unwrap();
        assert!(status.success(), "{status}\n{stderr}");
        assert_clean_startup(&stderr);
        println!("DSH PID {pid} after stdin EOF: {status}");
    }
}

fn result(response: Value) -> Value {
    assert!(response.get("error").is_none(), "{response}");
    response.get("result").unwrap().clone()
}

fn assert_clean_startup(stderr: &str) {
    assert!(
        !stderr.contains("patch:") && !stderr.contains("did not activate"),
        "{stderr}"
    );
}

fn assert_model(result: &Value) {
    let config = result["configOptions"].as_array().unwrap();
    assert!(
        config.iter().any(|option| {
            option["id"] == "model"
                && option["currentValue"]
                    .as_str()
                    .and_then(|route| serde_json::from_str::<[&str; 2]>(route).ok())
                    == Some([PROVIDER, MODEL])
        }),
        "{result}"
    );
}

fn tool_call(id: &str, name: &str, input: &Value) -> Value {
    json!({
        "sessionUpdate":"tool_call","toolCallId":id,"title":name,
        "kind":"other","status":"in_progress","rawInput":input
    })
}

fn tool_result<'a>(updates: &'a [Value], session: &str, id: &str, status: &str) -> &'a Value {
    let event = updates
        .iter()
        .find(|event| {
            event["update"]["sessionUpdate"] == "tool_call_update"
                && event["update"]["toolCallId"] == id
        })
        .unwrap_or_else(|| panic!("missing tool result for {id}: {updates:?}"));
    assert_eq!(event["sessionId"], session);
    assert_eq!(event["update"]["status"], status, "{event}");
    &event["update"]
}

fn assert_reply(updates: &[Value], session: &str) {
    assert!(
        updates.iter().any(|event| {
            event["sessionId"] == session
                && event["update"]["sessionUpdate"] == "agent_message_chunk"
                && event["update"]["content"] == json!({"type":"text","text":REPLY})
        }),
        "{updates:?}"
    );
}

fn write_input(path: impl AsRef<Path>) -> Value {
    json!({"file_path":path.as_ref(),"content":"b01 fixture\n"})
}

fn widen(mut input: Value, mode: &str) -> Value {
    input["sandbox_permissions"] = json!(mode);
    input["justification"] = json!(JUSTIFICATION);
    input
}

fn bash_input(command: &str) -> Value {
    json!({"command":command,"description":"Run the isolated acceptance fixture"})
}

fn permission_events(log: &str) -> Vec<Value> {
    log.lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|event| {
            matches!(
                event["type"].as_str(),
                Some("permission/preset" | "sandbox/mode" | "approval/policy")
            )
        })
        .collect()
}

fn assert_policy(log: &str, preset: &str, mode: &str, approval: &str) {
    let events = permission_events(log);
    for (event_type, expected) in [
        ("permission/preset", json!({"preset":preset})),
        ("sandbox/mode", json!({"mode":mode})),
        ("approval/policy", json!({"policy":approval})),
    ] {
        let event = events
            .iter()
            .rev()
            .find(|event| event["type"] == event_type)
            .unwrap();
        assert_eq!(event["data"], expected);
        println!("Persisted {event_type} {}", event["data"]);
    }
}

fn verify_headless(output: std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        output.status.success(),
        "{}\n{stderr}\n{stdout}",
        output.status
    );
    assert_clean_startup(&stderr);
    let events: Vec<Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    println!(
        "headless event types: {:?}",
        events
            .iter()
            .map(|event| &event["type"])
            .collect::<Vec<_>>()
    );
    assert!(stdout.contains(REPLY), "{stdout}");
    events
        .iter()
        .find_map(|event| event["sessionId"].as_str())
        .unwrap_or_else(|| panic!("missing headless sessionId: {stdout}"))
        .to_owned()
}

async fn wait_for_task(client: &ServiceClient, task: &TaskRecord) -> TaskRecord {
    client
        .wait(&WaitTaskRequest {
            task_id: task.id.clone(),
            timeout_secs: Some(20),
        })
        .await
        .unwrap()
}

async fn resume_task(client: &ServiceClient, task: &TaskRecord, prompt: &str) -> TaskRecord {
    let request: ResumeTaskRequest = serde_json::from_value(json!({
        "task_id": task.id, "prompt": prompt, "timeout_secs": 30
    }))
    .unwrap();
    let resumed = client.resume(&request).await.unwrap();
    let finished = wait_for_task(client, &resumed).await;
    assert_eq!(finished.state, TaskState::Succeeded, "{:?}", finished.error);
    assert_eq!(finished.provider_session_id, task.provider_session_id);
    assert_eq!(finished.output, REPLY);
    finished
}

async fn start_service(
    fixture: &Fixture,
    interactive_approval: bool,
    auto_review: bool,
) -> (ServiceClient, Child) {
    let data = fixture.root.path().join("service");
    let mut service = fixture
        .isolated_command(env!("CARGO_BIN_EXE_pivor"))
        .arg("--data-dir")
        .arg(&data)
        .arg("serve")
        .env("PIVOR_CLIENT_HOME", fixture.root.path().join("home"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let client = timeout(TIMEOUT, async {
        loop {
            assert!(
                service.try_wait().unwrap().is_none(),
                "Pivor exited before startup"
            );
            if let Ok(client) = ServiceClient::discover(&data).await {
                break client;
            }
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("Pivor startup timed out");
    let mut settings = client.settings().await.unwrap();
    for cli in &mut settings.clis {
        cli.enabled = cli.id == CliId::Deepseek;
        if cli.enabled {
            cli.executable = "dsh".into();
            cli.interactive_approval = interactive_approval;
            cli.auto_review = auto_review;
            cli.permission = PermissionMode::AllowEdits;
        }
    }
    client.save_settings(&settings).await.unwrap();
    (client, service)
}

async fn stop_service(client: &ServiceClient, mut service: Child) {
    client
        .stop_service(&StopServiceRequest {
            instance_id: client.service_status().await.unwrap().health.instance_id,
            active_task_ids: vec![],
        })
        .await
        .unwrap();
    assert!(
        timeout(TIMEOUT, service.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
}

#[tokio::test]
#[ignore = "requires an installed dsh 0.2.2-rc.5 or 0.3.0-rc.4"]
async fn production_discovers_models_and_runs_both_channels_with_resume() {
    let fixture = Fixture::in_directory(tempfile::tempdir().unwrap()).await;
    let cwd = &fixture.cwd;
    let target = cwd.join("subdir/approved.txt");
    let relative_target = cwd.join("relative.txt");
    let plain_target = cwd.join("plain.txt");
    let bash_target = cwd.join("denied-bash.txt");
    let mut bash = widen(
        bash_input("printf denied > denied-bash.txt"),
        "workspace-write",
    );
    bash["workdir"] = json!(cwd);
    if fixture.version == REGISTRY_VERSION {
        bash.as_object_mut().unwrap().remove("description");
    }
    let mut mock = Mock::start(vec![
        ModelStep::tool("toolu_plain", "write", &write_input(&plain_target))
            .without_tool("working_directory"),
        ModelStep::tool(
            "toolu_relative",
            "write",
            &widen(write_input("relative.txt"), "workspace-write"),
        )
        .after(&["read-only"]),
        ModelStep::tool("toolu_denied_bash", "bash", &bash).after(&["rejected escalating"]),
        ModelStep::tool(
            "toolu_approved",
            "write",
            &widen(write_input(&target), "workspace-write"),
        )
        .after(&["rejected escalating"]),
        ModelStep::text().after(&["Created file"]),
        ModelStep::text().after(&[
            "B01_PRODUCTION_ACP_FIRST",
            REPLY,
            "B01_PRODUCTION_ACP_RESUME",
        ]),
        ModelStep::text().after(&["B01_PRODUCTION_HEADLESS_FIRST"]),
        ModelStep::text().after(&[
            "B01_PRODUCTION_HEADLESS_FIRST",
            REPLY,
            "B01_PRODUCTION_HEADLESS_RESUME",
        ]),
    ])
    .await;
    fixture.configure_model(&mock).await;
    fs::create_dir(cwd.join("subdir")).unwrap();
    let data = fixture.root.path().join("service");
    let (client, service) = start_service(&fixture, true, false).await;
    let catalog = client
        .cli_models(&CliModelsRequest {
            cli_id: CliId::Deepseek,
            refresh: true,
            model: None,
        })
        .await
        .unwrap();
    let route = format!("{PROVIDER}/{MODEL}");
    assert!(catalog.model_list_supported);
    assert_eq!(catalog.default_model.as_deref(), Some(route.as_str()));
    assert!(catalog.models.iter().any(|model| model.id == route));
    let mut request: StartTaskRequest = serde_json::from_value(json!({
        "cli_id": "deepseek", "cwd": fixture.cwd,
        "prompt": "B01_PRODUCTION_ACP_FIRST", "worktree": false, "timeout_secs": 30
    }))
    .unwrap();
    let task = client.start(&request).await.unwrap();
    let waiting = wait_for_task(&client, &task).await;
    assert_eq!(
        waiting.state,
        TaskState::WaitingInput,
        "{:?}",
        waiting.error
    );
    assert_eq!(waiting.approvals.len(), 1);
    let denied = waiting.pending_approval().unwrap();
    let (title, input) = denied.detail.as_deref().unwrap().split_once('\n').unwrap();
    assert_eq!(title, "DeepSeek bash");
    assert_eq!(serde_json::from_str::<Value>(input).unwrap(), bash);
    client
        .answer_approval(
            &task.id,
            &ApprovalResponse {
                request_id: denied.request_id.clone(),
                decision: ApprovalDecision::Deny,
            },
        )
        .await
        .unwrap();
    let waiting = timeout(TIMEOUT, async {
        loop {
            let waiting = wait_for_task(&client, &task).await;
            if waiting
                .pending_approval()
                .is_none_or(|approval| approval.request_id != denied.request_id)
            {
                break waiting;
            }
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("Pivor did not move on to the next approval");
    assert_eq!(
        waiting.state,
        TaskState::WaitingInput,
        "{:?}",
        waiting.error
    );
    assert_eq!(waiting.approvals.len(), 2);
    let approval = waiting.pending_approval().unwrap();
    let (_, arguments) = approval
        .detail
        .as_deref()
        .unwrap()
        .split_once('\n')
        .unwrap();
    let arguments: Value = serde_json::from_str(arguments).unwrap();
    assert_eq!(arguments["file_path"], json!(target));
    assert_eq!(
        waiting
            .permission_context
            .as_ref()
            .unwrap()
            .native_mode
            .as_deref(),
        Some("read-only + ask")
    );
    let patch = fs::read_dir(&data)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(".pivor-deepseek-")
        })
        .expect("production ACP patch is missing");
    let composed = fixture
        .output(
            fixture
                .command()
                .args(["--profile", "acp", "--patch"])
                .arg(&patch)
                .arg("--dump-config"),
        )
        .await;
    for (id, setting) in [
        ("sandbox-policy", "mode: read-only"),
        ("approval", "policy: ask"),
        ("permission", "defaultPreset: read-only"),
    ] {
        let entry = exported_entry(&composed, id);
        assert!(entry.contains(setting), "{entry}");
    }
    if fixture.version == EXECUTOR_VERSION {
        assert!(exported_entry(&composed, "tool-working-directory").contains("disabled: true"));
        assert!(
            exported_entry(&composed, "tool-executor-native")
                .contains("@deepseek-ai/dsh-tool-executor-native")
        );
    } else {
        assert!(
            !composed
                .lines()
                .any(|line| line == "- id: tool-working-directory")
        );
        assert!(
            exported_entry(&composed, "tool-registry-native")
                .contains("@deepseek-ai/dsh-tool-registry-native")
        );
    }
    assert!(!exported_entry(&composed, "working-directory").contains("disabled: true"));
    if fixture.version == REGISTRY_VERSION
        || composed
            .lines()
            .any(|line| line == "- id: working-directory-context")
    {
        assert!(!exported_entry(&composed, "working-directory-context").contains("disabled: true"));
    }
    assert!(!target.exists() && !plain_target.exists() && !relative_target.exists());
    client
        .answer_approval(
            &task.id,
            &ApprovalResponse {
                request_id: approval.request_id.clone(),
                decision: ApprovalDecision::ApproveOnce,
            },
        )
        .await
        .unwrap();
    let finished = wait_for_task(&client, &task).await;
    assert_eq!(finished.state, TaskState::Succeeded, "{:?}", finished.error);
    assert_eq!(finished.exit_code, Some(0));
    assert_eq!(finished.output, REPLY);
    assert!(finished.provider_session_id.is_some());
    assert_eq!(finished.approvals[0].decision, Some(ApprovalDecision::Deny));
    assert_eq!(
        finished.approvals[1].decision,
        Some(ApprovalDecision::ApproveOnce)
    );
    assert!(
        finished
            .approvals
            .iter()
            .all(|approval| approval.detail.is_none())
    );
    assert_eq!(fs::read_to_string(target).unwrap(), "b01 fixture\n");
    assert!(
        !plain_target.exists()
            && !relative_target.exists()
            && !bash_target.exists()
            && !patch.exists()
    );
    assert!(
        resume_task(&client, &finished, "B01_PRODUCTION_ACP_RESUME")
            .await
            .interactive_approval
    );
    assert!(
        fixture
            .root
            .path()
            .join("dsh/pivor-acp-v1/sessions")
            .is_dir()
    );
    assert!(!fixture.root.path().join("dsh/sessions").exists());

    let mut settings = client.settings().await.unwrap();
    settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Deepseek)
        .unwrap()
        .interactive_approval = false;
    client.save_settings(&settings).await.unwrap();
    request.prompt = "B01_PRODUCTION_HEADLESS_FIRST".into();
    let task = client.start(&request).await.unwrap();
    let headless = wait_for_task(&client, &task).await;
    assert_eq!(headless.state, TaskState::Succeeded, "{:?}", headless.error);
    assert_eq!(headless.output, REPLY);
    assert!(!headless.interactive_approval);
    assert!(headless.provider_session_id.is_some());
    assert_ne!(headless.provider_session_id, finished.provider_session_id);
    assert!(
        !resume_task(&client, &headless, "B01_PRODUCTION_HEADLESS_RESUME")
            .await
            .interactive_approval
    );
    assert!(fixture.root.path().join("dsh/sessions").is_dir());
    mock.verify().await;
    stop_service(&client, service).await;
}

#[tokio::test]
#[ignore = "requires an installed dsh 0.3.0-rc.4"]
async fn production_auto_review_and_writable_roots_on_resume() {
    let host_tmp = Path::new("/tmp").canonicalize().unwrap();
    let mut temp_dir = env::temp_dir().canonicalize().unwrap();
    if temp_dir.starts_with(&host_tmp) {
        temp_dir = PathBuf::from("/var/tmp");
    }
    let fixture = Fixture::in_directory(tempfile::tempdir_in(temp_dir).unwrap()).await;
    if fixture.version != REGISTRY_VERSION {
        eprintln!("skipping native auto review on dsh {}", fixture.version);
        return;
    }
    let outside = fixture.cwd.parent().unwrap().join("outside");
    assert!(!outside.starts_with(host_tmp));
    let allowed = outside.join("auto-allowed.txt");
    let denied = outside.join("auto-denied.txt");
    let revoked = outside.join("root-revoked.txt");
    let mut mock = Mock::start(vec![
        ModelStep::tool("toolu_auto_allow", "write", &write_input(&allowed)),
        ModelStep::review(&allowed, json!({"risk":"low","decision":"allow"})),
        ModelStep::tool("toolu_auto_deny", "write", &write_input(&denied)).after(&["Created file"]),
        ModelStep::review(&denied, json!({"risk":"medium","decision":"deny"})),
        ModelStep::text().after(&["Auto review rejected tool"]),
        ModelStep::tool("toolu_root_granted", "write", &write_input(&denied))
            .after(&["B01_AUTO_REVIEW", "B01_ROOT_GRANTED"]),
        ModelStep::text().after(&["Created file", "auto-denied.txt"]),
        ModelStep::tool("toolu_root_revoked", "write", &write_input(&revoked))
            .after(&["B01_ROOT_GRANTED", "B01_ROOT_REVOKED"]),
        ModelStep::text().after(&["file access denied under workspace-write mode"]),
    ])
    .await;
    fixture.configure_model(&mock).await;
    let (client, service) = start_service(&fixture, false, true).await;
    let request: StartTaskRequest = serde_json::from_value(json!({
        "cli_id": "deepseek", "cwd": fixture.cwd,
        "prompt": "B01_AUTO_REVIEW", "worktree": false, "timeout_secs": 30
    }))
    .unwrap();
    let task = client.start(&request).await.unwrap();
    let mut finished = wait_for_task(&client, &task).await;
    assert_eq!(finished.state, TaskState::Succeeded, "{:?}", finished.error);
    assert_eq!(finished.output, REPLY);
    assert!(finished.provider_session_id.is_some());
    assert_eq!(fs::read_to_string(allowed).unwrap(), "b01 fixture\n");
    assert!(!denied.exists());

    for (prompt, grant_root) in [("B01_ROOT_GRANTED", true), ("B01_ROOT_REVOKED", false)] {
        let mut settings = client.settings().await.unwrap();
        let cli = settings
            .clis
            .iter_mut()
            .find(|cli| cli.id == CliId::Deepseek)
            .unwrap();
        cli.auto_review = false;
        cli.deepseek_sandbox.writable_roots = if grant_root {
            vec![outside.to_str().unwrap().into()]
        } else {
            vec![]
        };
        client.save_settings(&settings).await.unwrap();
        finished = resume_task(&client, &finished, prompt).await;
        assert_eq!(finished.session_id, task.session_id);
        assert_eq!(fs::read_to_string(&denied).unwrap(), "b01 fixture\n");
        assert!(!revoked.exists());
    }
    mock.verify().await;
    stop_service(&client, service).await;
}

#[tokio::test]
#[ignore = "requires an installed dsh 0.2.2-rc.5 or 0.3.0-rc.4"]
async fn acp_patch_and_one_shot_permissions() {
    let plain_write = write_input("plain-write.txt");
    let plain_edit = json!({"file_path":"edit.txt","old_string":"before","new_string":"after"});
    let plain_bash = bash_input("printf b01 > plain-bash.txt");
    let allowed = widen(write_input("approved.txt"), "workspace-write");
    let mut repeat = allowed.clone();
    repeat["content"] = json!("would overwrite the approved write");
    let edit = widen(plain_edit.clone(), "workspace-write");
    let bash = widen(plain_bash.clone(), "workspace-write");
    let outside = widen(write_input("../outside/denied.txt"), "danger-full-access");
    let temp_write = widen(write_input("../tmp/approved-temp.txt"), "workspace-write");
    let mut mock = Mock::start(vec![
        ModelStep::tool("toolu_plain_write", "write", &plain_write),
        ModelStep::tool("toolu_plain_edit", "edit", &plain_edit),
        ModelStep::tool("toolu_plain_bash", "bash", &plain_bash),
        ModelStep::text(),
        ModelStep::tool("toolu_allowed", "write", &allowed),
        ModelStep::tool("toolu_repeat", "write", &repeat).after(&["Created file"]),
        ModelStep::tool("toolu_edit", "edit", &edit).after(&["rejected escalating"]),
        ModelStep::text(),
        ModelStep::tool("toolu_bash", "bash", &bash),
        ModelStep::tool("toolu_outside", "write", &outside)
            .after(&["rejected escalating this command"]),
        ModelStep::text(),
        ModelStep::tool("toolu_temp", "write", &temp_write),
        ModelStep::text(),
    ])
    .await;
    let fixture = Fixture::new(&mock).await;
    let composed = fixture
        .output(
            fixture
                .profile("acp", &fixture.acp_patch)
                .arg("--dump-config"),
        )
        .await;
    for (id, setting) in [
        ("sandbox-policy", "mode: read-only"),
        ("sandbox-policy", "additionalWritableRoots: []"),
        ("approval", "policy: ask"),
        ("permission", "defaultPreset: read-only"),
        (
            "session-persistence-jsonl",
            fixture.sessions.to_str().unwrap(),
        ),
    ] {
        let entry = exported_entry(&composed, id);
        assert!(entry.contains(setting), "{entry}");
    }
    fs::write(fixture.cwd.join("edit.txt"), "before").unwrap();

    let mut acp = fixture.acp().await;
    let session = acp.new_session(&fixture).await;
    let prompt = acp
        .prompt(&session, "Attempt writes under the default policy.")
        .await;
    let updates = acp.finish_prompt(prompt, "end_turn").await;
    for (id, tool, input) in [
        ("toolu_plain_write", "write", &plain_write),
        ("toolu_plain_edit", "edit", &plain_edit),
    ] {
        assert!(
            updates.contains(&json!({"sessionId":session,"update":tool_call(id, tool, input)}))
        );
        let failure = tool_result(&updates, &session, id, "failed").to_string();
        assert!(failure.contains("read-only"), "{failure}");
    }
    assert!(updates.contains(&json!({
        "sessionId":session,"update":tool_call("toolu_plain_bash", "bash", &plain_bash)
    })));
    let bash_result = updates
        .iter()
        .find(|event| {
            event["update"]["sessionUpdate"] == "tool_call_update"
                && event["update"]["toolCallId"] == "toolu_plain_bash"
        })
        .unwrap();
    let bash_text = bash_result["update"]["content"].to_string();
    match bash_result["update"]["status"].as_str().unwrap() {
        "failed" => assert!(
            bash_text.contains("read-only") && bash_text.contains("no sandbox backend is usable")
        ),
        "completed" => {
            assert!(bash_text.contains("[exit code: ") && !bash_text.contains("[exit code: 0]"))
        }
        status => panic!("unexpected Bash tool result {status}: {bash_result}"),
    }
    assert_reply(&updates, &session);
    assert!(!fixture.cwd.join("plain-write.txt").exists());
    assert!(!fixture.cwd.join("plain-bash.txt").exists());
    assert_eq!(
        fs::read_to_string(fixture.cwd.join("edit.txt")).unwrap(),
        "before"
    );

    let prompt = acp
        .prompt(
            &session,
            "Exercise a one-use grant and reject subsequent requests.",
        )
        .await;
    let request_id = acp
        .permission(&session, "toolu_allowed", "write", &allowed)
        .await;
    assert!(!fixture.cwd.join("approved.txt").exists());
    acp.decide(request_id, "allow-once").await;
    let request_id = acp
        .permission(&session, "toolu_repeat", "write", &repeat)
        .await;
    assert_eq!(
        fs::read_to_string(fixture.cwd.join("approved.txt")).unwrap(),
        "b01 fixture\n"
    );
    acp.decide(request_id, "reject-once").await;
    let request_id = acp.permission(&session, "toolu_edit", "edit", &edit).await;
    acp.decide(request_id, "reject-once").await;
    let updates = acp.finish_prompt(prompt, "end_turn").await;
    assert!(
        tool_result(&updates, &session, "toolu_edit", "failed")
            .to_string()
            .contains("rejected escalating")
    );
    assert_reply(&updates, &session);
    assert_eq!(
        fs::read_to_string(fixture.cwd.join("approved.txt")).unwrap(),
        "b01 fixture\n"
    );
    assert_eq!(
        fs::read_to_string(fixture.cwd.join("edit.txt")).unwrap(),
        "before"
    );

    let prompt = acp
        .prompt(&session, "Reject bash and full-access escalation.")
        .await;
    let request_id = acp.permission(&session, "toolu_bash", "bash", &bash).await;
    acp.decide(request_id, "reject-once").await;
    let request_id = acp
        .permission(&session, "toolu_outside", "write", &outside)
        .await;
    acp.decide(request_id, "reject-once").await;
    let updates = acp.finish_prompt(prompt, "end_turn").await;
    let outside_result = tool_result(&updates, &session, "toolu_outside", "failed").to_string();
    assert!(
        outside_result.contains("rejected escalating")
            && outside_result.contains("danger-full-access")
    );
    assert_reply(&updates, &session);
    assert!(!fixture.cwd.join("plain-bash.txt").exists());
    assert!(!fixture.root.path().join("outside/denied.txt").exists());

    let prompt = acp
        .prompt(
            &session,
            "Verify the native temporary-directory write boundary.",
        )
        .await;
    let request_id = acp
        .permission(&session, "toolu_temp", "write", &temp_write)
        .await;
    let temp_path = fixture.root.path().join("tmp/approved-temp.txt");
    assert!(!temp_path.exists());
    acp.decide(request_id, "allow-once").await;
    tool_result(
        &acp.finish_prompt(prompt, "end_turn").await,
        &session,
        "toolu_temp",
        "completed",
    );
    assert_eq!(fs::read_to_string(temp_path).unwrap(), "b01 fixture\n");

    acp.close(&session).await;
    acp.exit().await;
    assert_policy(
        &fixture.persisted(&session),
        "read-only",
        "read-only",
        "ask",
    );
    assert!(!fixture.root.path().join("dsh/sessions").exists());
    mock.verify().await;
}

#[tokio::test]
#[ignore = "requires an installed dsh 0.2.2-rc.5 or 0.3.0-rc.4"]
async fn acp_cross_process_resume_keeps_context_and_permissions() {
    let write = write_input("resume-denied.txt");
    let escalation = widen(write.clone(), "workspace-write");
    let mut mock = Mock::start(vec![
        ModelStep::text(),
        ModelStep::tool("toolu_resume_default", "write", &write).after(&[
            "B01_ACP_HISTORY",
            REPLY,
            "B01_ACP_RESUME",
        ]),
        ModelStep::tool("toolu_resume_ask", "write", &escalation)
            .after(&["file access denied under read-only mode"]),
        ModelStep::text().after(&["rejected escalating"]),
    ])
    .await;
    let fixture = Fixture::new(&mock).await;
    let mut first = fixture.acp().await;
    let session = first.new_session(&fixture).await;
    let prompt = first.prompt(&session, "B01_ACP_HISTORY").await;
    assert_reply(&first.finish_prompt(prompt, "end_turn").await, &session);
    first.close(&session).await;
    first.exit().await;
    assert!(fixture.persisted(&session).contains("B01_ACP_HISTORY"));

    let mut next = fixture.acp().await;
    next.resume(&fixture, &session).await;
    let prompt = next.prompt(&session, "B01_ACP_RESUME").await;
    let request_id = next
        .permission(&session, "toolu_resume_ask", "write", &escalation)
        .await;
    next.decide(request_id, "reject-once").await;
    assert_reply(&next.finish_prompt(prompt, "end_turn").await, &session);
    assert!(!fixture.cwd.join("resume-denied.txt").exists());
    next.close(&session).await;
    next.exit().await;
    mock.verify().await;
}

#[tokio::test]
#[ignore = "requires an installed dsh 0.2.2-rc.5 or 0.3.0-rc.4"]
async fn acp_and_headless_share_session_history_and_permission_facts() {
    let default_write = write_input("headless-default.txt");
    let acp_write = write_input("acp-on-headless.txt");
    let full_access = widen(write_input("../outside/never.txt"), "danger-full-access");
    let headless_write = write_input("headless-on-acp.txt");
    let mut mock = Mock::start(vec![
        ModelStep::tool("toolu_headless", "write", &default_write),
        ModelStep::text(),
        ModelStep::tool("toolu_acp", "write", &acp_write).after(&[
            "B01_HEADLESS_HISTORY",
            REPLY,
            "B01_HEADLESS_TO_ACP",
        ]),
        ModelStep::tool("toolu_never", "write", &full_access),
        ModelStep::text().after(&["rejected escalating"]),
        ModelStep::text(),
        ModelStep::tool("toolu_headless_resume", "write", &headless_write).after(&[
            "B01_ACP_HISTORY",
            REPLY,
            "B01_ACP_TO_HEADLESS",
        ]),
        ModelStep::text().after(&["file access denied under read-only mode"]),
        ModelStep::tool("toolu_headless_override", "write", &headless_write)
            .after(&["B01_ACP_HISTORY", "B01_HEADLESS_OVERRIDE"]),
        ModelStep::text(),
    ])
    .await;
    let fixture = Fixture::new(&mock).await;
    let flags = [
        "--permission-mode",
        "workspace-write",
        "--approval-policy",
        "never",
    ];
    let headless_id = verify_headless(
        fixture
            .headless(true, None, &flags, "B01_HEADLESS_HISTORY")
            .await,
    );
    assert_eq!(
        fs::read_to_string(fixture.cwd.join("headless-default.txt")).unwrap(),
        "b01 fixture\n"
    );
    assert_policy(
        &fixture.persisted(&headless_id),
        "workspace-write",
        "workspace-write",
        "never",
    );

    let mut acp = fixture.acp().await;
    acp.resume(&fixture, &headless_id).await;
    let prompt = acp.prompt(&headless_id, "B01_HEADLESS_TO_ACP").await;
    let updates = acp.finish_prompt(prompt, "end_turn").await;
    tool_result(&updates, &headless_id, "toolu_acp", "completed");
    let rejection = tool_result(&updates, &headless_id, "toolu_never", "failed").to_string();
    assert!(rejection.contains("rejected escalating") && rejection.contains("danger-full-access"));
    assert_eq!(
        fs::read_to_string(fixture.cwd.join("acp-on-headless.txt")).unwrap(),
        "b01 fixture\n"
    );
    assert!(!fixture.root.path().join("outside/never.txt").exists());
    acp.close(&headless_id).await;
    assert_policy(
        &fixture.persisted(&headless_id),
        "workspace-write",
        "workspace-write",
        "never",
    );

    let acp_id = acp.new_session(&fixture).await;
    let prompt = acp.prompt(&acp_id, "B01_ACP_HISTORY").await;
    assert_reply(&acp.finish_prompt(prompt, "end_turn").await, &acp_id);
    acp.close(&acp_id).await;
    acp.exit().await;
    assert_policy(&fixture.persisted(&acp_id), "read-only", "read-only", "ask");

    let unshared = fixture
        .headless(false, Some(&acp_id), &[], "B01_UNSHARED")
        .await;
    let stderr = String::from_utf8(unshared.stderr).unwrap();
    assert!(
        !unshared.status.success() && stderr.contains("does not exist"),
        "{stderr}"
    );
    println!("headless with default session root: {stderr}");
    let adopted_id = verify_headless(
        fixture
            .headless(true, Some(&acp_id), &[], "B01_ACP_TO_HEADLESS")
            .await,
    );
    assert_eq!(adopted_id, acp_id);
    assert!(!fixture.cwd.join("headless-on-acp.txt").exists());
    assert_policy(&fixture.persisted(&acp_id), "read-only", "read-only", "ask");

    let adopted_id = verify_headless(
        fixture
            .headless(true, Some(&acp_id), &flags, "B01_HEADLESS_OVERRIDE")
            .await,
    );
    assert_eq!(adopted_id, acp_id);
    assert_eq!(
        fs::read_to_string(fixture.cwd.join("headless-on-acp.txt")).unwrap(),
        "b01 fixture\n"
    );
    assert_policy(
        &fixture.persisted(&acp_id),
        "workspace-write",
        "workspace-write",
        "never",
    );
    mock.verify().await;
}

#[tokio::test]
#[ignore = "requires an installed dsh 0.2.2-rc.5 or 0.3.0-rc.4"]
async fn acp_cancel_while_approval_is_pending_and_close() {
    let bash = widen(
        bash_input("printf started > cancelled-bash.txt"),
        "workspace-write",
    );
    let mut mock = Mock::start(vec![
        ModelStep::tool("toolu_cancel_waiting", "bash", &bash),
        ModelStep::text().after(&["B01_AFTER_CANCEL"]),
    ])
    .await;
    let fixture = Fixture::new(&mock).await;
    let mut acp = fixture.acp().await;
    let session = acp.new_session(&fixture).await;
    let prompt = acp.prompt(&session, "B01_CANCEL_PENDING").await;
    let pending = acp
        .permission(&session, "toolu_cancel_waiting", "bash", &bash)
        .await;
    acp.cancel(&session).await;
    acp.answer(pending, json!({"outcome":"cancelled"})).await;
    let updates = acp.finish_prompt(prompt, "cancelled").await;
    tool_result(&updates, &session, "toolu_cancel_waiting", "failed");
    assert!(!fixture.cwd.join("cancelled-bash.txt").exists());
    let prompt = acp.prompt(&session, "B01_AFTER_CANCEL").await;
    assert_reply(&acp.finish_prompt(prompt, "end_turn").await, &session);
    acp.close(&session).await;
    let id = acp.prompt(&session, "B01_ALREADY_CLOSED").await;
    let (closed, _) = acp.receive(id).await;
    assert_eq!(closed["error"]["code"], -32602);
    assert!(
        closed["error"]["message"]
            .as_str()
            .unwrap()
            .contains("unknown session"),
        "{closed}"
    );
    acp.exit().await;
    mock.verify().await;
}

#[tokio::test]
#[ignore = "requires dsh 0.2.2-rc.5 or 0.3.0-rc.4 and a working native shell sandbox"]
async fn acp_cancel_running_bash_reaps_the_subprocess() {
    let bash = widen(
        bash_input("printf '%s' \"$$\" > running.pid; exec /bin/sleep 25"),
        "workspace-write",
    );
    let mut mock = Mock::start(vec![ModelStep::tool("toolu_cancel_running", "bash", &bash)]).await;
    let fixture = Fixture::new(&mock).await;
    let mut acp = fixture.acp().await;
    let session = acp.new_session(&fixture).await;
    let prompt = acp.prompt(&session, "B01_CANCEL_RUNNING").await;
    let pending = acp
        .permission(&session, "toolu_cancel_running", "bash", &bash)
        .await;
    acp.decide(pending, "allow-once").await;
    let pid: libc::pid_t = timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(text) = fs::read_to_string(fixture.cwd.join("running.pid"))
                && let Ok(pid) = text.parse()
            {
                break pid;
            }
            tokio::select! {
                message = acp.next() => {
                    assert_ne!(message["params"]["update"]["sessionUpdate"], "tool_call_update",
                        "Bash finished before its subprocess started: {message}");
                }
                () = sleep(Duration::from_millis(20)) => {}
            }
        }
    })
    .await
    .expect("native Bash subprocess never reported its PID");
    assert!(pid > 0);
    assert_eq!(
        unsafe { libc::kill(pid, 0) },
        0,
        "test subprocess was not running"
    );
    acp.cancel(&session).await;
    acp.finish_prompt(prompt, "cancelled").await;
    acp.close(&session).await;
    acp.exit().await;
    timeout(Duration::from_secs(2), async {
        while unsafe { libc::kill(pid, 0) } == 0 {
            sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
    })
    .await
    .unwrap_or_else(|_| panic!("subprocess {pid} survived cancellation"));
    mock.verify().await;
}
