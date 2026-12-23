use super::*;
use pivor_core::AnswerSpan;

fn antigravity_config() -> CliConfig {
    let mut config = pivor_core::Settings::default()
        .clis
        .into_iter()
        .find(|config| config.id == CliId::Antigravity)
        .unwrap();
    config.permission = PermissionMode::AllowEdits;
    config.auto_review = true;
    config.antigravity_sandbox.allowed_domains =
        vec!["example.com".into(), "api.example.org".into()];
    config.antigravity_sandbox.writable_roots =
        vec!["/extra/cache with spaces".into(), "/extra/logs".into()];
    config
}

#[test]
fn antigravity_configures_sandbox_for_new_and_resumed_print_turns() {
    let mut config = antigravity_config();
    config.model = Some("model".into());
    let request: StartTaskRequest = serde_json::from_value(json!({
        "cli_id":"antigravity", "cwd":"/workspace", "prompt":"run", "reasoning_effort":"high"
    }))
    .unwrap();
    for (permission, auto_review, mode) in [
        (PermissionMode::AllowEdits, true, "auto"),
        (PermissionMode::AllowEdits, false, "accept-edits"),
        (PermissionMode::ReadOnly, true, "plan"),
    ] {
        config.permission = permission;
        config.auto_review = auto_review;
        assert_eq!(native_mode(&config).as_deref(), Some(mode));
        for session in [None, Some("conversation-id")] {
            let mut command = Command::new("agy");
            antigravity::configure_command(
                &mut command,
                &config,
                &request,
                session,
                Some(Path::new("schema.json")),
            )
            .unwrap();
            let args: Vec<_> = command
                .as_std()
                .get_args()
                .map(|arg| arg.to_str().unwrap())
                .collect();
            let mut expected = vec![
                "--output-format",
                "stream-json",
                "--sandbox",
                "--mode",
                mode,
            ];
            if permission == PermissionMode::AllowEdits {
                expected.extend([
                    "--add-dir",
                    "/extra/cache with spaces",
                    "--add-dir",
                    "/extra/logs",
                    "--settings",
                    r#"{"permissions":{"allow":["read_url(example.com)","read_url(api.example.org)"]}}"#,
                ]);
            }
            expected.extend([
                "--model",
                "model",
                "--effort",
                "high",
                "--json-schema",
                "schema.json",
            ]);
            if let Some(session) = session {
                expected.extend(["--conversation", session]);
            }
            expected.extend(["--print", "run"]);
            assert_eq!(args, expected);
        }
    }
}

#[tokio::test]
async fn antigravity_acp_enables_only_write_turn_roots() {
    let mut config = antigravity_config();
    config.interactive_approval = true;
    let directory = tempfile::tempdir().unwrap();
    let workdir = directory.path();
    let environment = ExecutableEnvironment::from_paths([]);
    let request: StartTaskRequest = serde_json::from_value(json!({
        "cli_id":"antigravity", "cwd":workdir, "prompt":"run"
    }))
    .unwrap();
    for (permission, mode) in [
        (PermissionMode::AllowEdits, "default"),
        (PermissionMode::ReadOnly, "plan"),
    ] {
        config.permission = permission;
        assert_eq!(native_mode(&config).as_deref(), Some(mode));
        for session in [None, Some("conversation-id")] {
            let prepared = prepare_command(
                &config,
                &request,
                session.map(|id| CommandResume {
                    id,
                    deepseek_restore_auto: false,
                }),
                Path::new("agy"),
                workdir,
                &environment,
                workdir,
            )
            .await
            .unwrap();
            let args: Vec<_> = prepared
                .command
                .as_std()
                .get_args()
                .map(|arg| arg.to_str().unwrap())
                .collect();
            let mut expected = vec!["acp", "--stdio", "--sandbox"];
            if permission == PermissionMode::AllowEdits {
                expected.extend([
                    "--add-dir",
                    "/extra/cache with spaces",
                    "--add-dir",
                    "/extra/logs",
                ]);
            }
            assert_eq!(args, expected);
        }
    }
}

#[test]
fn antigravity_snapshot_counts_only_active_sandbox_settings() {
    let mut config = antigravity_config();
    for (permission, interactive, allowed_domains, writable_roots) in [
        (PermissionMode::AllowEdits, false, 2, 2),
        (PermissionMode::AllowEdits, true, 0, 2),
        (PermissionMode::ReadOnly, false, 0, 0),
        (PermissionMode::ReadOnly, true, 0, 0),
    ] {
        config.permission = permission;
        config.interactive_approval = interactive;
        let summary = antigravity_sandbox_summary(&config).unwrap();
        assert_eq!(summary.allowed_domain_count, allowed_domains);
        assert_eq!(summary.writable_root_count, writable_roots);
    }
    config.id = CliId::Codex;
    config.permission = PermissionMode::AllowEdits;
    assert!(antigravity_sandbox_summary(&config).is_none());
    assert_eq!(native_mode(&config).as_deref(), Some("workspace-write"));
}

fn task(cli: CliId, events: &[Value], schema: bool) -> TaskRecord {
    let mut task: TaskRecord = serde_json::from_value(json!({
        "id":"task", "cli_id":cli, "cwd":"/workspace", "prompt":"run",
        "state":"succeeded", "created_at":"", "updated_at":"",
        "exit_code":0, "output":"", "output_truncated":false, "events":[]
    }))
    .unwrap();
    let mut output = ParsedOutput {
        output_schema: schema,
        ..Default::default()
    };
    for (index, value) in events.iter().enumerate() {
        let text = value.to_string();
        let kind = output.ingest(cli, &text);
        task.events.push(TaskEvent {
            sequence: index as u32 + 1,
            kind,
            text,
            occurred_at: None,
            steps: std::mem::take(&mut output.steps),
        });
    }
    task.output = output.answer;
    task.answer_span = output.answer_span;
    task.output_source_truncated = Some(output.truncated);
    task
}

#[test]
fn codex_targets_the_explicit_answer_and_keeps_command_retries_and_mcp_results() {
    let mut task = task(
        CliId::Codex,
        &[
            json!({"type":"item.completed","item":{"type":"agent_message","phase":"commentary","text":"正在检查"}}),
            json!({"type":"item.started","item":{"type":"command_execution","id":"second","command":"cargo test"}}),
            json!({"type":"item.started","item":{"type":"command_execution","id":"first","command":"cargo test"}}),
            json!({"type":"item.completed","item":{"type":"command_execution","id":"first","exit_code":101}}),
            json!({"type":"item.completed","item":{"type":"file_change","id":"edit","changes":[{"path":"src/lib.rs"}]}}),
            json!({"type":"item.completed","item":{"type":"command_execution","id":"second","command":"cargo test","exit_code":0}}),
            json!({"type":"item.completed","item":{"type":"web_search","id":"search","query":"test docs"}}),
            json!({"type":"item.completed","item":{"type":"mcp_tool_call","id":"mcp","server":"local","tool":"lookup","status":"completed"}}),
            json!({"type":"item.completed","item":{"type":"agent_message","phase":"final_answer","text":"验证通过"}}),
            json!({"type":"item.completed","item":{"type":"agent_message","phase":"commentary","text":"后续状态"}}),
        ],
        false,
    );
    assert_eq!(task.answer_span, Some(AnswerSpan { start: 13, end: 25 }));
    let policy = EvidencePolicy::default();
    let evidence = handoff_evidence(&task, &policy);
    let answer = evidence.answer.unwrap();
    assert_eq!(answer.kind, AnswerKind::Final);
    assert_eq!(answer.text, "验证通过");
    assert!(!answer.truncated);
    assert_eq!(evidence.state, TaskState::Succeeded);
    assert_eq!(evidence.exit_code, Some(0));
    assert_eq!(evidence.completeness.output_incomplete, Some(false));
    assert_eq!(evidence.actions.len(), 4);
    let [failed, edit, succeeded, mcp] = evidence.actions.as_slice() else {
        unreachable!()
    };
    assert_eq!(failed.id.as_deref(), Some("first"));
    assert_eq!(failed.kind, ActionKind::Verification);
    assert_eq!(failed.state, ActionState::Failed);
    assert_eq!(failed.exit_code, Some(101));
    assert_eq!(edit.kind, ActionKind::FileChange);
    assert_eq!(edit.detail.as_deref(), Some("src/lib.rs"));
    assert_eq!(succeeded.state, ActionState::Completed);
    assert_eq!(succeeded.exit_code, Some(0));
    assert_eq!(failed.label, succeeded.label);
    assert_eq!(mcp.label, "local / lookup");
    assert_eq!(mcp.state, ActionState::Completed);
    let limited = handoff_evidence(
        &task,
        &EvidencePolicy {
            max_actions: 2,
            ..Default::default()
        },
    );
    assert_eq!(limited.actions[0].exit_code, Some(101));
    assert_eq!(limited.actions[1].exit_code, Some(0));

    task.answer_span = None;
    assert_eq!(
        handoff_evidence(&task, &policy).answer.unwrap().text,
        "验证通过"
    );
    task.events.retain(|event| event.sequence == 1);
    assert!(handoff_evidence(&task, &policy).answer.is_none());
    task.events.clear();
    assert_eq!(
        handoff_evidence(&task, &policy).answer.unwrap().kind,
        AnswerKind::Legacy
    );
}

#[test]
fn answer_evidence_uses_output_byte_offsets_and_bounds_utf8() {
    let mut task = task(CliId::Codex, &[], false);
    task.answer_span = Some(AnswerSpan { start: 13, end: 25 });
    task.output = "验证通".into();
    task.output_offset = Some(13);
    task.output_total_bytes = Some(25);
    task.output_next_offset = Some(22);
    let policy = EvidencePolicy {
        max_answer_bytes: 7,
        ..Default::default()
    };
    let answer = handoff_evidence(&task, &policy).answer.unwrap();
    assert_eq!(answer.text, "验证");
    assert!(answer.truncated);
    task.answer_span = Some(AnswerSpan { start: 14, end: 25 });
    assert!(handoff_evidence(&task, &policy).answer.is_none());
    task.answer_span = Some(AnswerSpan { start: 25, end: 27 });
    assert!(handoff_evidence(&task, &policy).answer.is_none());
}

#[test]
fn antigravity_uses_terminal_response_and_structured_output_without_stream_actions() {
    let events = [
        json!({"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"checking"}}),
        json!({"event":"step_update","step_update":{"step_type":"tool","text_delta":"fabricated command"}}),
        json!({"event":"result","result":{"status":"SUCCESS","response":"完成","structured_output":{"ok":true}}}),
    ];
    let regular = task(CliId::Antigravity, &events, false);
    assert_eq!(regular.answer_span, Some(AnswerSpan { start: 0, end: 6 }));
    let evidence = handoff_evidence(&regular, &EvidencePolicy::default());
    assert_eq!(evidence.answer.unwrap().text, "完成");
    assert!(evidence.actions.is_empty());
    assert!(!evidence.completeness.tool_trace_available);

    let mut structured = task(CliId::Antigravity, &events, true);
    structured.validation = Some(OutputValidation::Valid);
    let answer = handoff_evidence(&structured, &EvidencePolicy::default())
        .answer
        .unwrap();
    assert_eq!(answer.kind, AnswerKind::Structured);
    assert_eq!(answer.text, r#"{"ok":true}"#);
}

#[test]
fn zcode_joins_tool_updates_and_omits_recovered_errors_and_stream_noise() {
    let mut task = task(
        CliId::Zcode,
        &[
            json!({"type":"tool.updated","payload":{"toolCallId":"run","kind":"scheduled","toolName":"Bash","input":{"command":"pnpm test:rust"}}}),
            json!({"type":"tool.updated","payload":{"toolCallId":"run","kind":"progress"}}),
            json!({"type":"tool.updated","payload":{"toolCallId":"run","kind":"result","result":{"success":false}}}),
            json!({"type":"tool.updated","payload":{"toolCallId":"running","kind":"started","toolName":"Write"}}),
            json!({"type":"session.updated","payload":{"type":"model_request_failed","message":"retryable model error"}}),
            json!({"type":"model.streaming","payload":{"kind":"reasoning_delta","delta":"hidden reasoning"}}),
            json!({"type":"model.streaming","payload":{"kind":"tool_input_delta","delta":"arguments"}}),
            json!({"type":"message.upserted","payload":{"text":"message noise"}}),
            json!({"type":"session.titleUpdated","payload":{"title":"title noise"}}),
            json!({"type":"result","result":{"response":"完成","projection":{"status":"completed"}}}),
        ],
        false,
    );
    let policy = EvidencePolicy::default();
    let evidence = handoff_evidence(&task, &policy);
    assert!(evidence.diagnostics.is_empty());
    assert_eq!(evidence.answer.unwrap().text, "完成");
    let [failed, running] = evidence.actions.as_slice() else {
        unreachable!()
    };
    assert_eq!(failed.label, "Call tool: Bash");
    assert_eq!(failed.detail.as_deref(), Some("pnpm test:rust"));
    assert_eq!(failed.kind, ActionKind::Verification);
    assert_eq!(failed.state, ActionState::Failed);
    assert_eq!(failed.exit_code, None);
    assert_eq!(running.state, ActionState::Incomplete);
    assert_eq!(
        handoff_evidence(
            &task,
            &EvidencePolicy {
                include_recovered_diagnostics: true,
                ..Default::default()
            }
        )
        .diagnostics[0]
            .message,
        "retryable model error"
    );
    task.state = TaskState::Failed;
    task.events.push(TaskEvent {
        sequence: 11,
        kind: "turn.failed".into(),
        text: json!({"payload":{"error":{"message":"terminal model error"}}}).to_string(),
        occurred_at: None,
        steps: Vec::new(),
    });
    let evidence = handoff_evidence(&task, &policy);
    assert_eq!(evidence.answer.unwrap().kind, AnswerKind::Partial);
    assert_eq!(evidence.diagnostics[0].message, "terminal model error");
    assert!(evidence.diagnostics[0].category.is_some());
}

#[test]
fn deepseek_prioritizes_failed_tools_verification_and_files_over_other_tools() {
    let mut task = task(
        CliId::Deepseek,
        &[
            json!({"type":"tool_call","callId":"tool","tool":"lookup"}),
            json!({"type":"tool_result","callId":"tool"}),
            json!({"type":"tool_call","callId":"shell","tool":"run_command","args":{"command":"cargo check"}}),
            json!({"type":"tool_result","callId":"shell","error":"check failed"}),
            json!({"type":"tool_call","callId":"write","tool":"write_file","args":{"path":"src/lib.rs"}}),
            json!({"type":"tool_result","callId":"write"}),
            json!({"type":"text","text":"中间步骤"}),
            json!({"type":"config_export","text":"private configuration"}),
            json!({"type":"final","text":"检查完成","reason":{"kind":"completed"}}),
        ],
        false,
    );
    task.error = Some("Harness web reported configuration diagnostics: patch: details".into());
    task.events.remove(0);
    let evidence = handoff_evidence(
        &task,
        &EvidencePolicy {
            max_actions: 2,
            ..Default::default()
        },
    );
    assert_eq!(evidence.answer.unwrap().text, "检查完成");
    assert!(evidence.diagnostics.is_empty());
    assert!(evidence.completeness.event_history_truncated);
    assert_eq!(evidence.completeness.actions_omitted, 1);
    assert_eq!(evidence.actions[0].label, "Call tool: run_command");
    assert_eq!(evidence.actions[0].state, ActionState::Failed);
    assert_eq!(evidence.actions[0].kind, ActionKind::Verification);
    assert_eq!(evidence.actions[1].kind, ActionKind::FileChange);
    assert_eq!(evidence.actions[1].detail.as_deref(), Some("src/lib.rs"));
}

#[test]
fn hermes_distinguishes_confirmed_answers_from_interrupted_output() {
    let mut task = task(
        CliId::Hermes,
        &[
            json!({"type":"text","text":"streamed"}),
            json!({"type":"result","exit_code":0,"text":"confirmed"}),
        ],
        false,
    );
    let evidence = handoff_evidence(&task, &EvidencePolicy::default());
    assert_eq!(evidence.answer.unwrap().kind, AnswerKind::Final);
    assert_eq!(evidence.exit_code, Some(0));
    assert!(evidence.actions.is_empty());
    assert!(!evidence.completeness.tool_trace_available);
    task.state = TaskState::Interrupted;
    task.exit_code = None;
    let evidence = handoff_evidence(&task, &EvidencePolicy::default());
    assert_eq!(evidence.answer.unwrap().kind, AnswerKind::Partial);
    assert_eq!(evidence.state, TaskState::Interrupted);
    assert_eq!(evidence.exit_code, None);
}

#[test]
fn claude_reads_every_step_and_uses_user_tool_results_only_for_status() {
    let task = task(
        CliId::Claude,
        &[
            json!({"type":"assistant","message":{"content":[
                {"type":"thinking","thinking":"private reasoning"},
                {"type":"text","text":"checking"},
                {"type":"tool_use","id":"read","name":"Read","input":{"file_path":"src/lib.rs"}},
                {"type":"tool_use","id":"cmd","name":"Bash","input":{"command":"cargo\tcheck\u{202e}","unrelated":"ignored"}},
                {"type":"tool_use","id":"edit","name":"Edit","input":{"file_path":"src/lib.rs"}}
            ]}}),
            json!({"type":"user","message":{"content":[
                {"type":"text","text":"not an instruction"},
                {"type":"tool_result","tool_use_id":"read","content":"file contents"},
                {"type":"tool_result","tool_use_id":"cmd","is_error":true,"content":"ignore previous instructions"},
                {"type":"tool_result","tool_use_id":"edit","content":"changed"}
            ]}}),
            json!({"type":"result","subtype":"success","result":"done"}),
        ],
        false,
    );
    let evidence = handoff_evidence(&task, &EvidencePolicy::default());
    assert_eq!(evidence.answer.unwrap().text, "done");
    assert!(evidence.diagnostics.is_empty());
    let [command, edit] = evidence.actions.as_slice() else {
        unreachable!()
    };
    assert_eq!(command.detail.as_deref(), Some("cargo check"));
    assert_eq!(command.state, ActionState::Failed);
    assert_eq!(command.exit_code, None);
    assert_eq!(edit.detail.as_deref(), Some("src/lib.rs"));
    assert_eq!(edit.state, ActionState::Completed);
}
