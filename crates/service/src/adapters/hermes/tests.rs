use super::*;
use pivor_core::{CliId, ExecutionStepKind};
use serde_json::json;

#[test]
fn summarizes_response_steps_and_leaves_unknown_events_unstructured() {
    let steps = execution_steps("text", &json!({"text":"  Checking\n files  "}));
    assert_eq!(steps[0].kind, Some(ExecutionStepKind::Message));
    assert_eq!(steps[0].detail.as_deref(), Some("Checking files"));
    assert!(execution_steps("tool_result", &json!({"success":false})).is_empty());
}

#[test]
fn parses_deltas_final_text_and_recoverable_tool_failures() {
    let mut output = ParsedOutput::default();
    for value in [
        json!({"type":"system","subtype":"init","session_id":""}),
        json!({"type":"text","text":"Caf"}),
        json!({"type":"text","text":"é"}),
        json!({"type":"tool_result","is_error":true}),
    ] {
        output.ingest(CliId::Hermes, &value.to_string());
    }
    assert_eq!(output.answer, "Café");
    assert_eq!(output.session_id, None);
    assert!(output.failure.is_none());
    output.ingest(CliId::Hermes, &json!({"type":"result","session_id":"native-session","exit_code":0,"text":"Complete result","replay_gap":true}).to_string());
    assert!(output.completed);
    assert!(output.failure.is_none());
    assert!(!output.execution_unconfirmed);
    assert_eq!(output.answer, "Complete result");
    assert_eq!(output.session_id.as_deref(), Some("native-session"));
}

#[test]
fn rejects_invalid_terminal_results_and_identifies_detached_work() {
    for value in [
        json!({"type":"result","text":"answer"}),
        json!({"type":"result","exit_code":"0","text":"answer"}),
        json!({"type":"result","exit_code":0}),
        json!({"type":"result","exit_code":0,"text":"answer","error":"failed"}),
        json!({"type":"result","exit_code":1,"text":"answer"}),
    ] {
        let mut output = ParsedOutput::default();
        output.ingest(CliId::Hermes, &value.to_string());
        assert!(output.failure.is_some(), "{value}");
    }
    for exit_code in [3, 75, 130] {
        let mut output = ParsedOutput::default();
        output.ingest(
            CliId::Hermes,
            &json!({"type":"result","exit_code":exit_code,"text":""}).to_string(),
        );
        assert!(output.execution_unconfirmed);
    }
}

#[test]
fn preserves_yaml_settings_and_handles_install_conflicts() {
    let server = json!({"command":"/path with spaces/pivor","args":["--data-dir","/data","mcp"]});
    let original =
        b"# user settings\nmodel: custom-model\nmcp_servers:\n  other:\n    command: keep\n";
    let (installed, changed) = merge_mcp_config(original, &server, false).unwrap();
    assert!(changed);
    assert!(
        std::str::from_utf8(&installed)
            .unwrap()
            .contains("# user settings")
    );
    let after: serde_yaml_ng::Value = serde_yaml_ng::from_slice(&installed).unwrap();
    assert_eq!(after["model"], "custom-model");
    assert_eq!(after["mcp_servers"]["other"]["command"], "keep");
    assert_eq!(
        after["mcp_servers"]["pivor"]["command"],
        "/path with spaces/pivor"
    );
    assert_eq!(
        merge_mcp_config(&installed, &server, false).unwrap(),
        (installed, false)
    );
    for original in [
        "mcp_servers:\n  pivor:\n    command: custom\n",
        "mcp_servers:\n  pivor:\n    enabled: false\n",
    ] {
        assert_eq!(
            merge_mcp_config(original.as_bytes(), &server, false)
                .unwrap_err()
                .code,
            "mcp_conflict"
        );
        let (installed, changed) = merge_mcp_config(original.as_bytes(), &server, true).unwrap();
        assert!(changed);
        assert!(!merge_mcp_config(&installed, &server, false).unwrap().1);
    }
    for invalid in [
        "[]",
        "mcp_servers: []",
        "mcp_servers: null",
        "model: [broken",
        "mcp_servers: {}\nmcp_servers: {}",
    ] {
        assert_eq!(
            merge_mcp_config(invalid.as_bytes(), &server, true)
                .unwrap_err()
                .code,
            "invalid_config"
        );
    }
    let (fresh, _) = merge_mcp_config(&[], &server, false).unwrap();
    assert!(!merge_mcp_config(&fresh, &server, false).unwrap().1);
}
#[test]
fn captures_reported_model_and_reasoning_in_init_and_result() {
    let mut output = crate::clis::ParsedOutput::default();
    output.ingest(
        pivor_core::CliId::Hermes,
        r#"{"type":"system","subtype":"init","model":"initial","reasoning":"low"}"#,
    );
    assert_eq!(output.resolved_model.as_deref(), Some("initial"));
    assert_eq!(output.resolved_reasoning_effort.as_deref(), Some("low"));
    output.ingest(pivor_core::CliId::Hermes, r#"{"type":"result","model":"actual","reasoning_effort":"high","exit_code":0,"text":"done"}"#);
    assert_eq!(output.resolved_model.as_deref(), Some("actual"));
    assert_eq!(output.resolved_reasoning_effort.as_deref(), Some("high"));
}
