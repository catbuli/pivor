use super::*;
use serde_json::json;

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
    let mut config = pivor_core::Settings::default().agents.remove(0);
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
                    args.iter().position(|arg| *arg == roots).unwrap()
                        < args.iter().position(|arg| *arg == "resume").unwrap()
                );
            }
        }
    }
}
