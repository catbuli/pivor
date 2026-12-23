use super::*;
use pivor_core::{ExecutionStepKind, ExecutionStepState};
use serde_json::json;

#[test]
fn command_steps_unwrap_shells_and_report_exit_codes() {
    for (command, expected) in [
        ("/bin/zsh -lc 'rg  needle src'", "rg needle src"),
        ("/bin/bash -lc \"cargo check\"", "cargo check"),
        (
            "sh -c 'printf \"%s\" '\\''done'\\'''",
            "printf \"%s\" 'done'",
        ),
        ("sh -c 'echo \"$1\"' sh 'done'", "'echo \"$1\"' sh 'done'"),
        ("echo 'sh -c data'", "echo 'sh -c data'"),
    ] {
        let steps = execution_steps(
            "item.completed",
            &json!({"item":{"type":"command_execution","id":"command","command":command,"status":"completed","exit_code":1}}),
        );
        assert_eq!(steps[0].title, expected);
        assert_eq!(steps[0].kind, Some(ExecutionStepKind::Command));
        assert_eq!(steps[0].state, ExecutionStepState::Failed);
        assert_eq!(steps[0].exit_code, Some(1));
    }
    let steps = execution_steps(
        "item.completed",
        &json!({"item":{"type":"command_execution","exit_code":i64::MAX}}),
    );
    assert_eq!(steps[0].state, ExecutionStepState::Failed);
    assert_eq!(steps[0].exit_code, None);
}

#[test]
fn summarizes_file_search_tool_and_commentary_steps() {
    let steps = execution_steps(
        "item.completed",
        &json!({"item":{"type":"file_change","changes":[
            {"path":"a.rs"},{"path":"b.rs"},{"path":"a.rs"},{"path":"c.rs"},{"path":"d.rs"},{"path":"e.rs"}
        ]}}),
    );
    assert_eq!(steps[0].kind, Some(ExecutionStepKind::FileChange));
    assert_eq!(steps[0].title, "Edit 5 files");
    assert_eq!(
        steps[0].detail.as_deref(),
        Some("a.rs, b.rs, c.rs, d.rs +1")
    );

    let steps = execution_steps(
        "item.completed",
        &json!({"item":{"type":"file_change","changes":[{"path":"src/main.rs"}]}}),
    );
    assert_eq!(steps[0].detail.as_deref(), Some("src/main.rs"));

    let steps = execution_steps(
        "item.updated",
        &json!({"item":{"type":"mcp_tool_call","server":"local","tool":"lookup"}}),
    );
    assert_eq!(steps[0].kind, Some(ExecutionStepKind::McpTool));
    assert_eq!(steps[0].title, "local / lookup");

    let steps = execution_steps(
        "item.started",
        &json!({"item":{"type":"web_search","query":"  rust\n UTF-8  "}}),
    );
    assert_eq!(steps[0].kind, Some(ExecutionStepKind::Search));
    assert_eq!(steps[0].detail.as_deref(), Some("rust UTF-8"));

    let mut output = ParsedOutput::default();
    output.ingest(
        pivor_core::CliId::Codex,
        r#"{"type":"item.completed","item":{"type":"agent_message","phase":"commentary","text":"  正在\n 检查工作区  "}}"#,
    );
    assert_eq!(output.steps[0].kind, Some(ExecutionStepKind::Message));
    assert_eq!(output.steps[0].detail.as_deref(), Some("正在 检查工作区"));
    assert_eq!(output.answer, "  正在\n 检查工作区  ");
}

#[test]
fn captures_model_and_effort_from_exec_events() {
    let mut output = ParsedOutput::default();
    output.ingest(
        CliId::Codex,
        r#"{"type":"thread.started","thread_id":"thread","model":"initial"}"#,
    );
    output.ingest(
        CliId::Codex,
        r#"{"type":"turn.started","turn":{"model":"actual","reasoning_effort":"high"}}"#,
    );
    output.ingest(CliId::Codex, r#"{"type":"turn.completed","model":" "}"#);
    assert_eq!(output.resolved_model.as_deref(), Some("actual"));
    assert_eq!(output.resolved_reasoning_effort.as_deref(), Some("high"));
}

#[test]
fn configures_network_and_writable_roots_without_granting_them_to_read_only_tasks() {
    let mut config = pivor_core::Settings::default().clis.remove(0);
    config.codex_sandbox.network_access = true;
    config.codex_sandbox.writable_roots = vec![
        "/extra/cache with spaces".into(),
        "/extra/\"quoted\"".into(),
    ];
    let request: StartTaskRequest = serde_json::from_value(
        json!({"cli_id":"codex", "cwd":"/workspace", "prompt":"--a-prompt"}),
    )
    .unwrap();
    for permission in [PermissionMode::AllowEdits, PermissionMode::ReadOnly] {
        config.permission = permission;
        for session in [None, Some("native-session")] {
            let mut command = Command::new("codex");
            configure_command(&mut command, &config, &request, session, None).unwrap();
            let args: Vec<_> = command
                .as_std()
                .get_args()
                .map(|arg| arg.to_str().unwrap())
                .collect();
            let allow_edits = permission == PermissionMode::AllowEdits;
            assert!(args.windows(2).any(|pair| pair
                == [
                    "-s",
                    if allow_edits {
                        "workspace-write"
                    } else {
                        "read-only"
                    }
                ]));
            let network = format!("sandbox_workspace_write.network_access={allow_edits}");
            assert!(args.windows(2).any(|pair| pair == ["-c", network.as_str()]));
            let roots = format!(
                "sandbox_workspace_write.writable_roots={}",
                if allow_edits {
                    serde_json::to_string(&config.codex_sandbox.writable_roots).unwrap()
                } else {
                    "[]".into()
                }
            );
            assert!(args.windows(2).any(|pair| pair == ["-c", roots.as_str()]));
            assert!(
                args.windows(2)
                    .any(|pair| pair == ["-c", "approval_policy=\"never\""])
            );
            assert_eq!(args.last(), Some(&request.prompt.as_str()));
            if session.is_some() {
                assert!(
                    args.windows(2)
                        .any(|pair| pair == ["-c", "approvals_reviewer=\"user\""])
                );
                assert!(
                    args.iter().position(|arg| *arg == roots).unwrap()
                        < args.iter().position(|arg| *arg == "resume").unwrap()
                );
            }
        }
    }
}

#[test]
fn configures_auto_review_for_new_and_resumed_write_turns() {
    let mut config = pivor_core::Settings::default().clis.remove(0);
    config.permission = PermissionMode::AllowEdits;
    config.auto_review = true;
    config.model = Some("model".into());
    config.codex_sandbox.network_access = true;
    config.codex_sandbox.writable_roots = vec!["/extra/cache with spaces".into()];
    let request: StartTaskRequest = serde_json::from_value(json!({
        "cli_id":"codex", "cwd":"/workspace", "prompt":"--a-prompt", "reasoning_effort":"high"
    }))
    .unwrap();
    for session in [None, Some("native-session")] {
        let mut command = Command::new("codex");
        configure_command(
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
            "exec",
            "--json",
            "--color",
            "never",
            "--skip-git-repo-check",
            "--approve-for-me",
            "-c",
            "sandbox_workspace_write.network_access=true",
            "-c",
            r#"sandbox_workspace_write.writable_roots=["/extra/cache with spaces"]"#,
            "--model",
            "model",
            "-c",
            r#"model_reasoning_effort="high""#,
        ];
        if session.is_some() {
            expected.push("resume");
        }
        expected.extend(["--output-schema", "schema.json", "--"]);
        expected.extend(session);
        expected.push("--a-prompt");
        assert_eq!(args, expected);
    }

    config.permission = PermissionMode::ReadOnly;
    let mut command = Command::new("codex");
    configure_command(
        &mut command,
        &config,
        &request,
        Some("native-session"),
        None,
    )
    .unwrap();
    let args: Vec<_> = command
        .as_std()
        .get_args()
        .map(|arg| arg.to_str().unwrap())
        .collect();
    assert!(!args.contains(&"--approve-for-me"));
    for expected in [
        ["-s", "read-only"],
        ["-c", r#"approval_policy="never""#],
        ["-c", r#"approvals_reviewer="user""#],
        ["-c", "sandbox_workspace_write.network_access=false"],
        ["-c", "sandbox_workspace_write.writable_roots=[]"],
    ] {
        assert!(args.windows(2).any(|pair| pair == expected));
    }
}
