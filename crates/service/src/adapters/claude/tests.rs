use super::*;
use bundled::bundled_executable_candidates;

#[test]
fn configures_permissions_overrides_schema_and_exact_resume() {
    let mut config = pivor_core::Settings::default()
        .clis
        .into_iter()
        .find(|cli| cli.id == CliId::Claude)
        .unwrap();
    assert!(config.enabled);
    assert_eq!(config.executable, "claude");
    assert_eq!(CliId::Claude.display_name(), "Claude Code");
    assert_eq!(serde_json::to_value(config.id).unwrap(), "claude");
    let mut request: StartTaskRequest = serde_json::from_value(
        json!({"cli_id":"claude", "cwd":"/workspace", "prompt":"--dangerously-skip-permissions"}),
    )
    .unwrap();
    for (permission, mode) in [
        (PermissionMode::ReadOnly, "plan"),
        (PermissionMode::AllowEdits, "acceptEdits"),
    ] {
        config.permission = permission;
        let mut command = Command::new("claude");
        configure_command(&mut command, &config, &request, None).unwrap();
        let args: Vec<_> = command
            .as_std()
            .get_args()
            .map(|arg| arg.to_str().unwrap())
            .collect();
        assert_eq!(
            args,
            [
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--permission-prompts",
                "none",
                "--permission-mode",
                mode,
                "--",
                &request.prompt
            ]
        );
        assert!(
            command
                .as_std()
                .get_envs()
                .any(|(name, value)| name == "CLAUDECODE" && value.is_none())
        );
    }
    config.model = Some("sonnet".into());
    request.reasoning_effort = Some("high".into());
    request.output_schema =
        Some(json!({"type":"object","properties":{"answer":{"type":"string"}}}));
    let mut command = Command::new("claude");
    configure_command(&mut command, &config, &request, Some("native-session")).unwrap();
    let args: Vec<_> = command
        .as_std()
        .get_args()
        .map(|arg| arg.to_str().unwrap())
        .collect();
    for pair in [
        ["--model", "sonnet"],
        ["--effort", "high"],
        ["--resume", "native-session"],
    ] {
        assert!(args.windows(2).any(|args| args == pair));
    }
    let schema = args
        .windows(2)
        .find(|args| args[0] == "--json-schema")
        .unwrap()[1];
    assert_eq!(
        serde_json::from_str::<Value>(schema).unwrap(),
        request.output_schema.unwrap()
    );
    assert!(!schema.contains('\n'));
    assert_eq!(&args[args.len() - 2..], ["--", &request.prompt]);
}

#[test]
fn parses_assistant_text_tool_steps_and_final_result() {
    let mut output = ParsedOutput::default();
    output.ingest(
        CliId::Claude,
        &json!({"type":"system","subtype":"init","session_id":"native-session"}).to_string(),
    );
    output.ingest(
        CliId::Claude,
        &json!({"type":"assistant","message":{"content":[
            {"type":"text","text":"正在检查"},
            {"type":"thinking","thinking":"private"},
            {"type":"tool_use","id":"tool-1","name":"Bash","input":{"command":"cargo check"}}
        ]}})
        .to_string(),
    );
    assert_eq!(output.answer, "正在检查");
    assert_eq!(output.steps.len(), 2);
    assert_eq!(output.steps[0].state, ExecutionStepState::Information);
    assert_eq!(output.steps[0].kind, Some(ExecutionStepKind::Message));
    assert_eq!(output.steps[0].detail.as_deref(), Some("正在检查"));
    assert_eq!(output.steps[1].state, ExecutionStepState::Running);
    assert_eq!(output.steps[1].id.as_deref(), Some("tool-1"));
    assert_eq!(output.steps[1].title, "Call tool: Bash");
    assert_eq!(output.steps[1].kind, Some(ExecutionStepKind::Command));
    assert_eq!(output.steps[1].detail.as_deref(), Some("cargo check"));
    for (is_error, state) in [
        (false, ExecutionStepState::Completed),
        (true, ExecutionStepState::Failed),
    ] {
        output.ingest(CliId::Claude, &json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tool-1","is_error":is_error,"content":"done"}]}}).to_string());
        assert_eq!(output.steps.len(), 1);
        assert_eq!(output.steps[0].id.as_deref(), Some("tool-1"));
        assert_eq!(output.steps[0].state, state);
        assert_eq!(output.steps[0].kind, None);
        assert_eq!(output.steps[0].detail, None);
        assert!(output.failure.is_none());
    }
    output.ingest(CliId::Claude, &json!({"type":"result","subtype":"success","is_error":false,"result":"最终答案","session_id":"native-session"}).to_string());
    assert!(output.completed);
    assert!(output.failure.is_none());
    assert_eq!(output.answer, "最终答案");
    assert_eq!(output.session_id.as_deref(), Some("native-session"));
    output.ingest(CliId::Claude, r#"{"type":"system","session_id":" "}"#);
    assert_eq!(output.session_id.as_deref(), Some("native-session"));
    assert!(output.steps.is_empty());
}

#[test]
fn reports_terminal_errors_with_specific_descriptions() {
    for (value, expected) in [
        (
            json!({"is_error":true,"error":"permission denied","errors":["fallback"],"result":"fallback"}),
            "permission denied",
        ),
        (
            json!({"subtype":"error_max_turns","errors":["turn limit",{"message":"try again"}]}),
            "turn limit; try again",
        ),
        (
            json!({"subtype":"error_during_execution","error":{"message":"execution failed"}}),
            "execution failed",
        ),
        (
            json!({"subtype":"error_max_budget_usd","result":"budget exceeded"}),
            "budget exceeded",
        ),
        (
            json!({"subtype":"error_during_execution","error":{},"errors":[{"message":"specific failure"}]}),
            "specific failure",
        ),
        (
            json!({"subtype":"error_max_structured_output_retries"}),
            "error_max_structured_output_retries",
        ),
    ] {
        let mut output = ParsedOutput::default();
        ingest_output(&mut output, "result", &value);
        assert!(output.completed);
        assert!(output.failure.as_deref().unwrap().contains(expected));
    }
}

#[test]
fn uses_structured_output_only_when_requested_and_resets_truncation() {
    for enabled in [true, false] {
        let mut output = ParsedOutput {
            output_schema: enabled,
            ..Default::default()
        };
        output.append_delta(&"€".repeat(pivor_core::MAX_LOG_BYTES));
        assert!(output.truncated);
        output.ingest(CliId::Claude, &json!({"type":"result","subtype":"success","structured_output":{"answer":"完成"},"result":"text answer"}).to_string());
        assert_eq!(
            output.answer,
            if enabled {
                r#"{"answer":"完成"}"#
            } else {
                "text answer"
            }
        );
        assert!(!output.truncated);
        assert!(output.completed);
        output.ingest(
            CliId::Claude,
            r#"{"type":"result","subtype":"success","structured_output":null,"result":"fallback"}"#,
        );
        assert_eq!(output.answer, "fallback");
    }
    let mut output = ParsedOutput::default();
    output.append_answer("keep incremental answer");
    output.ingest(
        CliId::Claude,
        r#"{"type":"result","subtype":"success","structured_output":{"answer":42}}"#,
    );
    assert_eq!(output.answer, "keep incremental answer");
}

#[test]
fn merges_stdio_mcp_and_preserves_user_and_project_settings() {
    let server = json!({"command":"/path with spaces/pivor","args":["--data-dir","/data","mcp","--client","claude"]});
    let original = json!({"theme":"dark","projects":{"/workspace":{"mcpServers":{"project":{"command":"keep"}},"hasTrustDialogAccepted":true}},"mcpServers":{"other":{"command":"other"}}});
    let (installed, changed) =
        merge_mcp_config(&serde_json::to_vec(&original).unwrap(), &server, false).unwrap();
    assert!(changed);
    let saved: Value = serde_json::from_slice(&installed).unwrap();
    assert_eq!(saved["theme"], original["theme"]);
    assert_eq!(saved["projects"], original["projects"]);
    assert_eq!(
        saved["mcpServers"]["other"],
        original["mcpServers"]["other"]
    );
    assert_eq!(saved["mcpServers"]["pivor"]["type"], "stdio");
    assert_eq!(saved["mcpServers"]["pivor"]["command"], server["command"]);
    assert_eq!(saved["mcpServers"]["pivor"]["args"], server["args"]);
    assert_eq!(
        merge_mcp_config(&installed, &server, false).unwrap(),
        (installed, false)
    );
    let legacy = serde_json::to_vec(&json!({"mcpServers":{"pivor":server}})).unwrap();
    assert_eq!(
        merge_mcp_config(&legacy, &server, false).unwrap(),
        (legacy, false)
    );
    for conflicting in [
        json!({"command":"custom"}),
        json!({"command":server["command"],"args":server["args"],"type":"http"}),
        json!({"command":server["command"],"args":server["args"],"env":{"EXTRA":"value"}}),
    ] {
        let original = serde_json::to_vec(&json!({"mcpServers":{"pivor":conflicting}})).unwrap();
        assert_eq!(
            merge_mcp_config(&original, &server, false)
                .unwrap_err()
                .code,
            "mcp_conflict"
        );
        let (replaced, changed) = merge_mcp_config(&original, &server, true).unwrap();
        assert!(changed);
        assert!(!merge_mcp_config(&replaced, &server, false).unwrap().1);
    }
    for invalid in [
        b"[".as_slice(),
        b"[]",
        b"null",
        br#"{"mcpServers":null}"#,
        br#"{"mcpServers":[]}"#,
    ] {
        assert_eq!(
            merge_mcp_config(invalid, &server, true).unwrap_err().code,
            "invalid_config"
        );
    }
    assert!(merge_mcp_config(&[], &server, false).unwrap().1);
}

#[test]
fn installs_a_backed_up_user_skill_and_only_code_mode_mcp() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(
        mcp_config_path(home.path()),
        home.path().join(".claude.json")
    );
    let files = plugin_files(home.path());
    assert_eq!(files.len(), 1);
    assert_eq!(
        files[0].path,
        home.path().join(".claude/skills/pivor/SKILL.md")
    );
    assert!(files[0].backup_on_replace);
    let skill = std::str::from_utf8(&files[0].contents).unwrap();
    for expected in [
        "mcp__pivor__",
        "Bash",
        "run_in_background: true",
        "wait_command",
        "task_wait",
        "task_result",
        "idempotency_key",
        "task_resume",
        "read_only",
        "Claude Code",
    ] {
        assert!(skill.contains(expected), "{expected}");
    }
    assert!(!skill.contains("{{SKILL_VERSION}}"));
}

#[test]
fn scans_both_bundled_layouts_in_semantic_version_order() {
    let home = tempfile::tempdir().unwrap();
    let directory = home
        .path()
        .join("Library/Application Support/Claude/claude-code");
    let expected = [
        "v3.0.0/claude",
        "2.10.0/claude.app/Contents/MacOS/claude",
        "2.10.0/claude",
        "2.10.0-beta.11/claude",
        "2.10.0-beta.2/claude",
        "2.9.9/claude.app/Contents/MacOS/claude",
    ];
    for name in expected
        .into_iter()
        .chain(["not-a-version/claude", "2.10/claude"])
    {
        let path = directory.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "cli").unwrap();
    }
    std::fs::create_dir_all(directory.join("9.0.0/claude")).unwrap();
    assert_eq!(
        bundled_executable_candidates(&directory),
        expected.map(|name| directory.join(name))
    );
    assert!(bundled_executable_candidates(&directory.join("missing")).is_empty());
}

#[cfg(unix)]
#[test]
fn preserves_bundled_symlink_entry_points() {
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("native-cli");
    std::fs::write(&target, "cli").unwrap();
    let linked = directory.path().join("2.10.0/claude");
    std::fs::create_dir_all(linked.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&target, &linked).unwrap();
    assert_eq!(
        bundled_executable_candidates(directory.path()),
        vec![linked]
    );
}

#[test]
fn reads_reported_models_and_per_model_effort_without_inventing_options() {
    let catalog = stream_model_catalog(&json!({"models":[
            {"value":"default","displayName":"Default","supportsEffort":true,"supportedEffortLevels":["low","custom"]},
            {"value":"quick","displayName":"Quick","supportsEffort":false,"supportedEffortLevels":["high"]},
            {"value":"unknown"},
            {"value":"default","displayName":"Duplicate"},
            {"value":"bad\nmodel"},
            {"displayName":"Missing ID"}
        ]})).unwrap();
    assert!(catalog.model_list_supported);
    assert!(catalog.reasoning_override);
    assert_eq!(catalog.default_model.as_deref(), Some("default"));
    assert_eq!(catalog.models.len(), 3);
    assert_eq!(catalog.models[0].reasoning_efforts, ["low", "custom"]);
    assert_eq!(catalog.reasoning_efforts, ["low", "custom"]);
    assert!(catalog.models[1].reasoning_efforts.is_empty());
    assert_eq!(catalog.models[2].name, "unknown");
    assert!(catalog.models[2].reasoning_efforts.is_empty());
    for response in [json!({}), json!({"models":[]}), json!({"models":[{}]})] {
        assert!(stream_model_catalog(&response).is_err());
    }
}

#[cfg(unix)]
#[tokio::test]
async fn queries_initialization_without_sending_a_prompt_or_loading_client_integrations() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let executable = directory.path().join("claude");
    std::fs::write(&executable, r#"#!/bin/sh
if [ "$1" = "--help" ]; then
  printf '%s\n' '--input-format --strict-mcp-config --setting-sources --settings --disable-slash-commands --no-session-persistence' '--effort <level> (low, high)'
  exit 0
fi
printf '%s\n' "$@" > arguments
IFS= read -r request
printf '%s' "$request" > request
printf '%s\n' '{"type":"control_response","response":{"request_id":"other","subtype":"success","response":{"models":[]}}}'
printf '%s\n' '{"type":"control_response","response":{"request_id":"pivor-models","subtype":"success","response":{"models":[{"value":"account-model","displayName":"Account model","supportsEffort":true,"supportedEffortLevels":["low","high"]}]}}}'
while IFS= read -r extra; do exit 7; done
"#).unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut command = Command::new(&executable);
    command.current_dir(directory.path());
    let mut help = Command::new(&executable);
    help.current_dir(directory.path());
    let catalog = query_models(command, help).await.unwrap();
    assert_eq!(catalog.models[0].id, "account-model");
    let request: Value =
        serde_json::from_str(&std::fs::read_to_string(directory.path().join("request")).unwrap())
            .unwrap();
    assert_eq!(request["type"], "control_request");
    assert_eq!(request["request"]["subtype"], "initialize");
    let arguments = std::fs::read_to_string(directory.path().join("arguments")).unwrap();
    assert!(arguments.contains("--strict-mcp-config\n--mcp-config\n{\"mcpServers\":{}}"));
    assert!(arguments.contains("--settings\n{\"disableAllHooks\":true}"));
    assert!(arguments.contains("--no-session-persistence"));
    std::fs::write(
        &executable,
        "#!/bin/sh\nprintf '%s\\n' '--model <model>' '--effort <level> (low, high)'\n",
    )
    .unwrap();
    let fallback = query_models(Command::new(&executable), Command::new(&executable))
        .await
        .unwrap();
    assert!(!fallback.model_list_supported);
    assert!(fallback.models.is_empty());
    assert_eq!(fallback.reasoning_efforts, ["low", "high"]);
}

#[test]
fn parses_wrapped_effort_options_without_guessing_model_lists() {
    for help in [
        "  --effort <level>  Effort level for the current session\n                    (low, medium, high, xhigh, max)\n  --model <model> model ID",
        "--effort <level> Effort (choices: \"low\", \"medium\", \"high\", \"xhigh\", \"max\")",
        "--effort <level> (low|medium|high|xhigh|max)",
    ] {
        let catalog = model_catalog(help);
        assert_eq!(catalog.cli_id, CliId::Claude);
        assert_eq!(
            catalog.reasoning_efforts,
            ["low", "medium", "high", "xhigh", "max"]
        );
        assert!(catalog.model_override);
        assert!(catalog.reasoning_override);
        assert!(!catalog.model_list_supported);
        assert!(catalog.models.is_empty());
    }
    for help in [
        "--model <model>",
        "--effort <level> Effort\n--model <model> Models (low, high)",
    ] {
        let catalog = model_catalog(help);
        assert!(catalog.reasoning_efforts.is_empty());
        assert!(!catalog.reasoning_override);
    }
}
#[test]
fn model_from_assistant_overrides_init_and_result_is_only_a_fallback() {
    let mut output = crate::clis::ParsedOutput::default();
    output.ingest(
        pivor_core::CliId::Claude,
        r#"{"type":"system","subtype":"init","model":"sonnet","effort":"high"}"#,
    );
    assert_eq!(output.resolved_model.as_deref(), Some("sonnet"));
    assert_eq!(output.resolved_reasoning_effort.as_deref(), Some("high"));
    output.ingest(
        pivor_core::CliId::Claude,
        r#"{"type":"assistant","message":{"model":"sonnet-version"}}"#,
    );
    output.ingest(
        pivor_core::CliId::Claude,
        r#"{"type":"result","model":"other"}"#,
    );
    assert_eq!(output.resolved_model.as_deref(), Some("sonnet-version"));

    let mut output = crate::clis::ParsedOutput::default();
    output.ingest(
        pivor_core::CliId::Claude,
        r#"{"type":"result","modelUsage":{"a":{},"b":{}}}"#,
    );
    assert_eq!(output.resolved_model, None);
    output.ingest(
        pivor_core::CliId::Claude,
        r#"{"type":"result","model":" ","modelUsage":{"a":{}}}"#,
    );
    assert_eq!(output.resolved_model.as_deref(), Some("a"));
}
