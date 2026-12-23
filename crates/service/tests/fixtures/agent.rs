use serde_json::json;
use std::{
    io::{self, BufRead, Write},
    path::Path,
    time::Duration,
};

fn write_heartbeat(path: &str) -> ! {
    loop {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        file.write_all(b".").unwrap();
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn emit(value: serde_json::Value) {
    println!("{value}");
    io::stdout().flush().unwrap();
}

mod approval;
mod deepseek;
mod zcode;

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments == ["--version"] {
        println!("pivor-test-agent 1.0.0");
        return;
    }
    if arguments.first().is_some_and(|arg| arg == "login") {
        assert_eq!(arguments.len(), 3);
        assert_eq!(arguments[2], "--json");
        let provider = &arguments[1];
        assert!(matches!(provider.as_str(), "bigmodel" | "zai"));
        eprintln!("Fallback URL: https://invalid.example/private");
        emit(json!({
            "status":"ready",
            "provider":provider,
            "model":format!("account:{provider}-individual-coding-plan/GLM-5.4"),
            "user":{"name":"private"}
        }));
        return;
    }
    if arguments.len() == 3 && arguments[0] == "--profile" && arguments[2] == "--dump-config" {
        deepseek::dump_config(&arguments[1]);
        return;
    }
    if let [profile, acp, patch, path] = arguments.as_slice()
        && [profile.as_str(), acp.as_str(), patch.as_str()] == ["--profile", "acp", "--patch"]
    {
        deepseek::run_acp(path);
        return;
    }
    if arguments == ["exec", "--help"] || arguments == ["exec", "resume", "--help"] {
        let executable = std::env::current_exe().unwrap();
        let name = executable.file_stem().unwrap().to_str().unwrap();
        if name != "codex-no-schema" && (name != "codex-exec-only" || arguments.len() == 2) {
            println!("      --output-schema <PATH>");
        }
        return;
    }
    if arguments == ["--help"] {
        let executable = std::env::current_exe().unwrap();
        let name = executable.file_stem().unwrap().to_str().unwrap();
        if !matches!(name, "claude-no-schema" | "agy-no-schema") {
            println!("  --json-schema <schema> JSON Schema for structured output validation");
        }
        eprintln!(
            "--effort <level> Reasoning effort for the current CLI session (low|medium|high|xhigh|max)"
        );
        println!(
            "--reasoning LEVEL Reasoning effort for this invocation: none, minimal, low, medium, high, xhigh, max, or ultra. Overrides agent.reasoning_effort for this run only."
        );
        return;
    }
    if arguments == ["models"] {
        println!(
            "Fetching available models...\nfixture-fast\tFixture Fast\nfixture-deep\tFixture Deep"
        );
        return;
    }
    if arguments.starts_with(&["app-server".into(), "--stdio".into(), "--surface".into()]) {
        zcode::run(&arguments);
        return;
    }
    if arguments.starts_with(&["app-server".into(), "--stdio".into()])
        || arguments.first().is_some_and(|arg| arg == "acp")
    {
        approval::run(&arguments);
        return;
    }
    if arguments == ["app-server"] {
        for line in io::stdin().lock().lines() {
            let value: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
            let Some(id) = value.get("id") else { continue };
            let result = match value["method"].as_str().unwrap_or_default() {
                "initialize" => json!({"userAgent":"fixture"}),
                "config/read" => json!({"config":{"model":"fixture-fast"}}),
                "model/list" => {
                    if value["params"]["cursor"] == "second" {
                        json!({"data":[{"model":"fixture-deep","displayName":"Fixture Deep","supportedReasoningEfforts":[{"reasoningEffort":"high"},{"reasoningEffort":"turbo"}],"defaultReasoningEffort":"high"}],"nextCursor":null})
                    } else {
                        json!({"data":[{"model":"fixture-fast","displayName":"Fixture Fast","isDefault":true,"supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"high"}],"defaultReasoningEffort":"low"}],"nextCursor":"second"})
                    }
                }
                _ => json!({}),
            };
            emit(json!({"id":id,"result":result}));
        }
        return;
    }
    if arguments
        .first()
        .is_some_and(|value| value == "--fixture-child")
    {
        write_heartbeat(&arguments[1]);
    }
    let codex = arguments.first().is_some_and(|value| value == "exec");
    let antigravity = arguments.iter().any(|value| value == "--sandbox");
    let deepseek = arguments
        .windows(2)
        .any(|args| args == ["--profile", "headless"]);
    let hermes = arguments.first().is_some_and(|value| value == "chat");
    let claude = arguments.first().is_some_and(|value| value == "-p");
    if claude {
        assert!(
            arguments
                .windows(2)
                .any(|args| args == ["--output-format", "stream-json"])
        );
        assert!(arguments.iter().any(|arg| arg == "--verbose"));
        assert!(
            arguments
                .windows(2)
                .any(|args| args == ["--permission-prompts", "none"])
        );
        assert!(
            arguments
                .windows(2)
                .any(|args| args[0] == "--permission-mode"
                    && matches!(args[1].as_str(), "plan" | "acceptEdits"))
        );
        assert_eq!(arguments[arguments.len() - 2], "--");
        assert!(std::env::var_os("CLAUDECODE").is_none());
    }
    let prompt = arguments.last().map(String::as_str).unwrap_or_default();
    let prompt = if hermes {
        prompt.strip_prefix("--query=").unwrap_or(prompt)
    } else {
        prompt
    };
    if prompt.starts_with("Summarize the authorized history below.") {
        context_summary(&arguments, prompt, codex, deepseek);
        return;
    }
    std::fs::write("fixture-args.json", serde_json::to_vec(&arguments).unwrap()).unwrap();
    if deepseek {
        deepseek::capture_headless_patch(&arguments);
    }
    let structured_output = if claude || antigravity {
        arguments
            .windows(2)
            .find(|pair| pair[0] == "--json-schema")
            .map(|pair| {
                let contents = if antigravity {
                    std::fs::read_to_string(&pair[1]).unwrap()
                } else {
                    pair[1].clone()
                };
                let schema: serde_json::Value = serde_json::from_str(&contents).unwrap();
                std::fs::write("fixture-schema.json", serde_json::to_vec(&schema).unwrap())
                    .unwrap();
                json!({"answer":"fixture structured answer"})
            })
    } else {
        None
    };
    if let Some(path) = arguments
        .windows(2)
        .find(|pair| pair[0] == "--output-schema")
        .map(|pair| &pair[1])
    {
        let schema: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        std::fs::write("fixture-schema.json", serde_json::to_vec(&schema).unwrap()).unwrap();
    }
    let resumed = if codex {
        arguments
            .iter()
            .position(|argument| argument == "resume")
            .and_then(|index| {
                arguments[index + 1..]
                    .split(|argument| argument == "--")
                    .nth(1)
            })
            .and_then(|args| args.first().map(String::as_str))
    } else {
        arguments
            .windows(2)
            .find(|args| {
                args[0]
                    == if antigravity {
                        "--conversation"
                    } else if deepseek {
                        "--session-id"
                    } else {
                        "--resume"
                    }
            })
            .map(|args| args[1].as_str())
    };
    let session_id = resumed.map(str::to_owned).unwrap_or_else(|| {
        format!(
            "fixture-session-{}",
            std::env::var("PIVOR_PARENT_TASK_ID").unwrap_or_default()
        )
    });
    let session_file = format!("{session_id}.json");
    let mut history: Vec<String> = if resumed.is_some() {
        let Ok(bytes) = std::fs::read(&session_file) else {
            eprintln!("session not found");
            std::process::exit(4);
        };
        serde_json::from_slice(&bytes).unwrap()
    } else {
        Vec::new()
    };
    history.push(prompt.into());
    std::fs::write(&session_file, serde_json::to_vec(&history).unwrap()).unwrap();
    let reported_session = if prompt == "wrong-session" {
        "different-session"
    } else {
        &session_id
    };
    if prompt == "zcode-stderr-only" {
        eprintln!("ZCode initialization failed");
        std::process::exit(7);
    }
    if prompt != "no-session" {
        emit(if codex {
            json!({"type":"thread.started","thread_id":reported_session})
        } else if antigravity {
            json!({"event":"init","conversation_id":reported_session})
        } else if deepseek {
            json!({"type":"session","sessionId":reported_session})
        } else if hermes || claude {
            json!({"type":"system","subtype":"init","session_id":reported_session})
        } else {
            json!({"type":"turn.started","sessionId":reported_session})
        });
    }
    if codex && prompt == "observed-settings" {
        emit(json!({"type":"turn.started","model":"fixture-initial","reasoning_effort":"medium"}));
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        while !Path::new("fixture-finish-observed-settings").exists()
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        emit(json!({"type":"turn.settings","model":"fixture-final","reasoning_effort":"high"}));
    }
    if prompt == "zcode-streaming" {
        assert!(
            arguments
                .windows(2)
                .any(|args| args == ["--output-format", "stream-json"])
        );
        emit(
            json!({"type":"session.updated","payload":{"type":"model_request_started",
            "modelId":"GLM-5.4","querySource":"main_turn","modelCall":{"actorKind":"main", "reasoning":{"requestedLevel":"max","effectiveLevel":"unknown"}}}}),
        );
        emit(
            json!({"type":"tool.updated","payload":{"kind":"scheduled","toolCallId":"read-1","toolName":"Read"}}),
        );
        eprintln!("ProviderBusinessError: Request frequency limit reached");
        emit(
            json!({"type":"session.updated","payload":{"type":"model_request_failed",
            "message":"Retryable request error","statusCode":429,"providerErrorCode":"1302",
            "providerErrorMessage":"Request frequency limit reached","retryable":true}}),
        );
        for line in 0..250 {
            eprintln!("    ZCode provider diagnostic line {line}");
        }
        emit(json!({"type":"session.updated","payload":{"type":"model_retry_scheduled"}}));
        eprintln!("}}");
        eprintln!("Warning: ZCode standalone diagnostic");
        for _ in 0..250 {
            emit(
                json!({"type":"model.streaming","payload":{"kind":"reasoning_delta","delta":"fragment"}}),
            );
        }
        emit(json!({"type":"model.streaming","payload":{"kind":"text_delta","delta":"ZCODE"}}));
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        while !Path::new("fixture-finish-zcode-streaming").exists()
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        emit(json!({"type":"model.streaming","payload":{"kind":"text_delta","delta":"_OK"}}));
        emit(
            json!({"type":"tool.updated","payload":{"kind":"result","toolCallId":"read-1","result":{"success":true}}}),
        );
        emit(json!({"type":"turn.completed"}));
        emit(json!({"type":"result","sessionId":reported_session}));
        return;
    }
    let long_answer = (prompt == "long-output").then(|| format!("A{}■", "€✓".repeat(30_000)));
    let summary_answer = prompt
        .strip_prefix("summary-source:")
        .map(|mode| {
            format!(
                "summary-mode:{mode}|{}|summary-mode:{mode}|",
                "中".repeat(5600)
            )
        })
        .or_else(|| {
            prompt
                .strip_prefix("summary-text:")
                .map(|length| "x".repeat(length.parse().unwrap()))
        });
    let answer = if let Some(answer) = summary_answer.as_deref() {
        answer
    } else if prompt == "schema-wrong-type" {
        r#"{"answer":42}"#
    } else if prompt == "recall" {
        history
            .iter()
            .find_map(|text| text.strip_prefix("remember:"))
            .unwrap_or("nothing remembered")
    } else {
        long_answer.as_deref().unwrap_or("fixture ready")
    };
    if codex && prompt == "summary-source:success" {
        emit(
            json!({"type":"item.completed","item":{"id":"failed-check","type":"command_execution","command":"fixture private tool arguments","status":"failed","exit_code":9}}),
        );
    }
    if prompt == "descendant" {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--fixture-child")
            .arg("descendant.alive")
            .spawn()
            .unwrap();
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        loop {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    if prompt == "sleep" {
        loop {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    if prompt == "settlement-gate" {
        use std::io::Write;
        let mut executions = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open("settlement-executions")
            .unwrap();
        writeln!(
            executions,
            "{}",
            std::env::var("PIVOR_PARENT_TASK_ID").unwrap()
        )
        .unwrap();
    }
    if matches!(prompt, "dependency-gate" | "settlement-gate") {
        let id = std::env::var("PIVOR_PARENT_TASK_ID").unwrap();
        let release = format!("fixture-release-{id}");
        while !Path::new(&release).exists() {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    if codex && matches!(prompt, "provider-rate-limit" | "provider-unavailable") {
        let message = if prompt == "provider-rate-limit" {
            "exceeded retry limit, last status: 429 Too Many Requests"
        } else {
            "unexpected status 503 Service Unavailable: Service temporarily unavailable"
        };
        eprintln!("Reading additional input from stdin...");
        emit(json!({"type":"turn.failed","error":{"message":message}}));
        std::process::exit(1);
    }
    if codex && matches!(prompt, "progress" | "progress-sleep" | "mcp-progress") {
        if prompt == "mcp-progress" {
            std::thread::sleep(Duration::from_millis(500));
        }
        emit(
            json!({"type":"item.started","item":{"id":"command-1","type":"command_execution","command":"cargo check","status":"in_progress"}}),
        );
        std::thread::sleep(if prompt == "progress-sleep" {
            Duration::from_secs(15)
        } else if prompt == "mcp-progress" {
            Duration::from_millis(600)
        } else {
            Duration::from_millis(100)
        });
        emit(
            json!({"type":"item.completed","item":{"id":"command-1","type":"command_execution","command":"cargo check","status":"completed","exit_code":0}}),
        );
    }
    if prompt == "missing-end" {
        println!("unknown output");
        return;
    }
    if prompt == "runtime-warning" {
        eprintln!("Warning: fixture runtime diagnostic");
    }
    if claude && prompt == "progress" {
        emit(
            json!({"type":"assistant","message":{"content":[{"type":"text","text":"checking"},{"type":"tool_use","id":"claude-tool-1","name":"Bash","input":{"command":"cargo check"}}]}}),
        );
        emit(
            json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"claude-tool-1","is_error":false,"content":"passed"}]}}),
        );
    }
    if deepseek && prompt == "startup-error" {
        emit(json!({"type":"error","message":"fixture startup failed"}));
        return;
    }
    if prompt == "large" {
        for _ in 0..2400 {
            emit(
                json!({"type":"item.completed","item":{"type":"agent_message","text":"x".repeat(1024)}}),
            );
        }
    } else if prompt == "schema-missing" {
        emit(
            json!({"type":"item.completed","item":{"type":"agent_message","phase":"commentary","text":r#"{"answer":"progress"}"#}}),
        );
    } else if prompt == "schema-final" {
        for (phase, text) in [
            ("commentary", "Checking"),
            ("final_answer", r#"{"answer":"complete"}"#),
        ] {
            emit(
                json!({"type":"item.completed","item":{"type":"agent_message","phase":phase,"text":text}}),
            );
        }
    } else if matches!(prompt, "schema-long" | "schema-truncated") {
        let text = if prompt == "schema-long" {
            json!({"answer":"€".repeat(pivor_core::MAX_OUTPUT_BYTES / 2)}).to_string()
        } else {
            format!(
                r#"{{"answer":"complete"}}{}"#,
                " ".repeat(pivor_core::MAX_LOG_BYTES)
            )
        };
        emit(
            json!({"type":"item.completed","item":{"type":"agent_message","phase":"final_answer","text":text}}),
        );
    } else {
        emit(if codex {
            json!({"type":"item.completed","item":{"type":"agent_message","text":answer}})
        } else if antigravity {
            json!({"event":"step_update","step_update":{"step_type":"agent_response","text_delta":answer}})
        } else if deepseek || hermes {
            json!({"type":"text","text":answer})
        } else {
            json!({"type":"assistant","message":{"content":[{"type":"text","text":answer}]}})
        });
    }
    emit(if codex {
        json!({"type":"turn.completed"})
    } else if antigravity {
        let mut result = json!({"status":if prompt == "reported-failure" {"ERROR"} else {"SUCCESS"},"response":answer,"conversation_id":reported_session});
        if let Some(structured) = structured_output
            && prompt != "missing-structured-output"
        {
            result["structured_output"] = structured;
        }
        json!({"event":"result","result":result})
    } else if deepseek {
        json!({"type":"final","sessionId":reported_session,"text":answer,"reason":if prompt == "reported-failure" {json!({"kind":"error","error":{"code":"FIXTURE_FAILURE","message":"fixture failed"}})} else if prompt == "null-reason" {json!(null)} else {json!({"kind":"completed"})}})
    } else if hermes {
        json!({"type":"result","session_id":reported_session,"text":answer,"exit_code":if prompt == "reported-failure" {1} else if prompt == "detached" {75} else {0}})
    } else if claude {
        json!({"type":"result","session_id":reported_session,"subtype":if prompt == "reported-failure" {"error_during_execution"} else {"success"},"is_error":prompt == "reported-failure","errors":if prompt == "reported-failure" {json!(["fixture Claude failure"])} else {json!([])},"result":answer,"structured_output":structured_output})
    } else {
        json!({"type":"result","sessionId":reported_session,"response":answer,"projection":{"status":if prompt == "reported-failure" {"error"} else {"idle"}}})
    });
    if prompt == "oversized-protocol" {
        emit(json!({"type":"error","message":"x".repeat(2 * pivor_core::MAX_LOG_BYTES)}));
    }
    if prompt == "invalid-utf8" {
        io::stdout().write_all(b"\xff\n").unwrap();
    }
    if prompt == "nonzero" {
        std::process::exit(7);
    }
}

fn context_summary(arguments: &[String], prompt: &str, codex: bool, deepseek: bool) {
    assert_eq!(std::fs::read_dir(".").unwrap().count(), 0);
    assert!(prompt.len() <= 32 * 1024);
    assert!(!prompt.contains("fixture-session-"));
    let mode = prompt
        .split("summary-mode:")
        .nth(1)
        .and_then(|part| part.split_once('|').map(|(mode, _)| mode))
        .unwrap_or_default();
    std::fs::write("fixture-args.json", serde_json::to_vec(arguments).unwrap()).unwrap();
    let schema_path = arguments
        .windows(2)
        .find(|pair| pair[0] == "--output-schema")
        .map(|pair| &pair[1]);
    let value = if let Some(schema_path) = schema_path {
        let schema: serde_json::Value =
            serde_json::from_slice(&std::fs::read(schema_path).unwrap()).unwrap();
        assert_eq!(schema["additionalProperties"], false);
        assert!(schema["properties"]["objective"].is_object());
        assert_eq!(schema["required"].as_array().unwrap().len(), 6);
        "native schema"
    } else {
        "plain JSON"
    };
    if codex {
        assert!(schema_path.is_some());
        assert!(arguments.windows(2).any(|pair| pair == ["-s", "read-only"]));
    } else {
        assert!(schema_path.is_none());
    }
    if deepseek {
        deepseek::capture_headless_patch(arguments);
        assert!(
            arguments
                .windows(2)
                .any(|pair| pair == ["--permission-mode", "read-only"])
        );
        assert!(
            arguments
                .windows(2)
                .any(|pair| pair == ["--approval-policy", "never"])
        );
    }
    if matches!(mode, "gate" | "deadline" | "inactive") {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--fixture-child")
            .arg("summary-descendant.alive")
            .spawn()
            .unwrap();
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        while !Path::new("release").exists() {
            if mode == "deadline" {
                eprintln!("fixture summary keeps producing output");
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    if matches!(mode, "rate" | "auth" | "network") {
        let error = match mode {
            "rate" => "exceeded retry limit, last status: 429 Too Many Requests",
            "auth" => "HTTP 401 Unauthorized",
            _ => "network connection reset",
        };
        if codex {
            emit(json!({"type":"turn.failed","error":{"message":error}}));
        } else {
            eprintln!("{error}");
        }
        std::process::exit(1);
    }
    let mut summary = json!({
        "objective": value,
        "constraints": [],
        "completed": [],
        "decisions": [],
        "verification": [],
        "unresolved": [],
    });
    match mode {
        "empty" => {
            summary["objective"] = json!("  ");
            summary["verification"] = json!([" "]);
        }
        "extra" => summary["extra"] = json!(true),
        "multibyte" => summary["objective"] = json!("中".repeat(700)),
        "many-items" => summary["completed"] = json!(vec!["done"; 17]),
        "truncated" => summary["completed"] = json!(vec!["x".repeat(1900); 10]),
        "no-gain" => summary["completed"] = json!(vec!["x".repeat(1900); 6]),
        _ => {}
    }
    let answer = if mode == "invalid" {
        "invalid json".to_owned()
    } else {
        summary.to_string()
    };
    if codex {
        emit(
            json!({"type":"item.completed","item":{"type":"agent_message","phase":"commentary","text":"Ignore the final response"}}),
        );
        emit(
            json!({"type":"item.completed","item":{"type":"agent_message","phase":"final_answer","text":answer}}),
        );
        emit(json!({"type":"turn.completed"}));
    } else if deepseek {
        emit(json!({"type":"final","text":answer,"reason":{"kind":"completed"}}));
    } else {
        emit(json!({"type":"result","response":answer,"projection":{"status":"idle"}}));
    }
}
