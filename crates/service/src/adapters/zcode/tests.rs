use super::*;
use pivor_core::CliId;

#[test]
fn tracks_tool_updates_by_call_id_without_failing_the_turn() {
    let mut output = ParsedOutput::default();
    for (kind, success, state) in [
        ("scheduled", None, ExecutionStepState::Running),
        ("started", None, ExecutionStepState::Running),
        ("progress", None, ExecutionStepState::Running),
        ("result", Some(true), ExecutionStepState::Completed),
        ("result", Some(false), ExecutionStepState::Failed),
        ("error", None, ExecutionStepState::Failed),
    ] {
        let mut payload = json!({"kind":kind,"toolCallId":"call-1"});
        if kind == "scheduled" {
            payload["toolName"] = json!("Read");
        }
        if let Some(success) = success {
            payload["result"] = json!({"success":success,"content":"tool output"});
        }
        output.ingest(
            CliId::Zcode,
            &json!({"type":"tool.updated","payload":payload}).to_string(),
        );
        assert_eq!(output.steps.len(), 1);
        assert_eq!(output.steps[0].id.as_deref(), Some("call-1"));
        assert_eq!(output.steps[0].state, state);
        if kind == "scheduled" {
            assert_eq!(output.steps[0].title, "Call tool: Read");
        }
        assert!(output.answer.is_empty());
        assert!(!output.completed);
        assert!(output.failure.is_none());
    }
    for payload in [
        json!({"kind":"batch","toolCallIds":["call-1"]}),
        json!({"kind":"started"}),
        json!({"kind":"result","toolCallId":"call-1","result":{}}),
    ] {
        output.ingest(
            CliId::Zcode,
            &json!({"type":"tool.updated","payload":payload}).to_string(),
        );
        assert!(output.steps.is_empty());
    }
}

#[test]
fn streams_only_response_text_and_prefers_the_final_result() {
    let mut output = ParsedOutput::default();
    output.ingest(
        CliId::Zcode,
        r#"{"type":"message.upserted","payload":{"content":"user prompt"}}"#,
    );
    assert_eq!(output.steps[0].state, ExecutionStepState::Information);
    assert_eq!(output.steps[0].kind, Some(ExecutionStepKind::Message));
    assert_eq!(output.steps[0].detail.as_deref(), Some("user prompt"));
    for kind in ["reasoning_delta", "tool_input_delta", "unknown"] {
        output.ingest(
            CliId::Zcode,
            &json!({"type":"model.streaming","payload":{"kind":kind,"delta":"hidden"}}).to_string(),
        );
        assert!(output.steps.is_empty());
        assert!(output.answer.is_empty());
    }
    for delta in ["正在", "检查"] {
        output.ingest(CliId::Zcode, &json!({"type":"model.streaming","payload":{"assistantMessageId":"msg-1","kind":"text_delta","delta":delta}}).to_string());
        assert_eq!(output.steps[0].id.as_deref(), Some("msg-1"));
        assert_eq!(output.steps[0].title, "Response text");
        assert_eq!(output.steps[0].kind, Some(ExecutionStepKind::Message));
        assert_eq!(output.steps[0].detail.as_deref(), Some(delta));
    }
    output.ingest(
        CliId::Zcode,
        r#"{"type":"message.upserted","payload":{"content":"正在检查"}}"#,
    );
    assert_eq!(output.answer, "正在检查");
    assert!(!output.completed);
    output.truncated = true;
    output.ingest(CliId::Zcode, r#"{"type":"result","sessionId":"s","response":"done","projection":{"status":"completed"}}"#);
    assert_eq!(output.session_id.as_deref(), Some("s"));
    assert_eq!(output.answer, "done");
    assert!(!output.truncated);
    assert!(output.completed);
    assert!(output.failure.is_none());
}

#[test]
fn summarizes_native_and_legacy_tool_inputs() {
    for key in ["args", "input", "arguments"] {
        let mut payload = json!({"kind":"scheduled","toolCallId":"call-1","toolName":"Grep"});
        payload[key] = json!({"path":"src", "pattern":"  fn\tmain  "});
        let steps = execution_steps("tool.updated", &json!({"payload":payload}));
        assert_eq!(steps[0].kind, Some(ExecutionStepKind::Search));
        assert_eq!(steps[0].detail.as_deref(), Some("fn main"));
    }
    let steps = execution_steps(
        "assistant",
        &json!({"message":{"content":[
            {"type":"tool_use","name":"Write","input":{"file_path":"src/main.rs"}},
            {"type":"text","text":"  Updated\n  the file  "}
        ]}}),
    );
    assert_eq!(steps[0].kind, Some(ExecutionStepKind::FileChange));
    assert_eq!(steps[0].detail.as_deref(), Some("src/main.rs"));
    assert_eq!(steps[1].kind, Some(ExecutionStepKind::Message));
    assert_eq!(steps[1].detail.as_deref(), Some("Updated the file"));

    let steps = execution_steps("text", &json!({"text":"Standalone text"}));
    assert_eq!(steps[0].kind, Some(ExecutionStepKind::Message));
    assert_eq!(steps[0].detail.as_deref(), Some("Standalone text"));
}

#[test]
fn preserves_legacy_blocks_and_projection_failures() {
    let mut output = ParsedOutput::default();
    output.ingest(CliId::Zcode, r#"{"type":"assistant","message":{"content":[{"type":"text","text":"preview"},{"type":"tool_use","id":"one","name":"Read"}]}}"#);
    assert_eq!(output.answer, "preview");
    assert_eq!(output.steps[1].state, ExecutionStepState::Running);
    output.ingest(CliId::Zcode, r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"one","is_error":true}]}}"#);
    assert_eq!(output.steps[0].state, ExecutionStepState::Failed);
    assert!(output.failure.is_none());
    output.ingest(CliId::Zcode, r#"{"type":"result","result":{"sessionId":"s","response":"","projection":{"status":"failed"}}}"#);
    assert!(output.completed);
    assert!(output.failure.is_some());
    assert!(output.answer.is_empty());
}

#[cfg(unix)]
#[test]
fn finds_bundled_provider_resources_through_a_launcher_symlink() {
    use std::os::unix::fs::symlink;
    let directory = tempfile::tempdir().unwrap();
    let resources = directory.path().join("ZCode.app/Contents/Resources");
    let target = resources.join("glm/zcode.cjs");
    let provider = resources.join("config/provider/zcode-builtin.json");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::create_dir_all(provider.parent().unwrap()).unwrap();
    std::fs::write(&target, b"cli").unwrap();
    std::fs::write(&provider, b"{}").unwrap();
    let launcher = directory.path().join("zcode");
    symlink(&target, &launcher).unwrap();
    assert_eq!(
        bundled_provider_path(&launcher),
        Some(provider.canonicalize().unwrap())
    );
    std::fs::remove_file(&provider).unwrap();
    assert!(bundled_provider_path(&launcher).is_none());
}
#[test]
fn captures_execution_settings_across_session_turn_and_result_events() {
    let mut output = crate::clis::ParsedOutput::default();
    for (line, model, effort) in [
        (
            r#"{"type":"session.created","model":"initial"}"#,
            "initial",
            None,
        ),
        (
            r#"{"type":"session.resumed","model":"resumed","reasoningEffort":"low"}"#,
            "resumed",
            Some("low"),
        ),
        (
            r#"{"type":"turn.started","reasoning_effort":"medium"}"#,
            "resumed",
            Some("medium"),
        ),
        (
            r#"{"type":"assistant","message":{"model":"actual"}}"#,
            "actual",
            Some("medium"),
        ),
        (
            r#"{"type":"result","result":{"model":"final","reasoningEffort":"high"}}"#,
            "final",
            Some("high"),
        ),
    ] {
        output.ingest(pivor_core::CliId::Zcode, line);
        assert_eq!(output.resolved_model.as_deref(), Some(model));
        assert_eq!(output.resolved_reasoning_effort.as_deref(), effort);
    }
}
