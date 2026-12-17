use crate::adapters::ParsedOutput;
use pivor_core::{CliId, TaskFailureCategory, TaskFailureSource};
use serde_json::json;

#[test]
fn adapters_normalize_their_terminal_error_shapes_without_scanning_tool_results() {
    for (id, event, expected) in [
        (
            CliId::Codex,
            json!({"type":"turn.failed", "error":{"message":"Limit reached", "code":"rate_limit_exceeded", "status":429}}),
            TaskFailureCategory::RateLimit,
        ),
        (
            CliId::Antigravity,
            json!({"event":"result", "result":{"status":"ERROR", "error":{"message":"Connection dropped", "code":"ECONNRESET"}}}),
            TaskFailureCategory::Network,
        ),
        (
            CliId::Zcode,
            json!({"type":"result", "is_error":true, "error":{"message":"Insufficient balance", "code":"insufficient_quota", "status":429}}),
            TaskFailureCategory::QuotaExceeded,
        ),
        (
            CliId::Deepseek,
            json!({"type":"final", "reason":{"kind":"error", "error":{"message":"Unavailable", "status_code":503}}}),
            TaskFailureCategory::ServiceUnavailable,
        ),
        (
            CliId::Hermes,
            json!({"type":"result", "exit_code":1, "text":"", "error":"getaddrinfo ENOTFOUND example.com"}),
            TaskFailureCategory::Network,
        ),
        (
            CliId::Claude,
            json!({"type":"result", "is_error":true, "subtype":"error_during_execution", "errors":[{"message":"Credentials rejected", "code":"authentication_error", "status":401}]}),
            TaskFailureCategory::Authentication,
        ),
    ] {
        let mut output = ParsedOutput::default();
        output.ingest(id, &event.to_string());
        let failure = output.failure_detail.unwrap();
        assert_eq!(failure.category, expected, "{id:?}");
        assert_eq!(failure.source, TaskFailureSource::Cli);
        assert_eq!(output.failure.as_deref(), Some(failure.message.as_str()));
    }
    for id in CliId::ALL {
        let mut output = ParsedOutput::default();
        output.ingest(id, &json!({"type":"item.completed", "item":{"type":"command_execution", "command":"npm test", "exit_code":1,"aggregated_output":"ENOTFOUND 429 Too Many Requests permission denied"}}).to_string());
        assert!(output.failure.is_none());
        assert!(output.failure_detail.is_none());
        output.ingest(id, &json!({"type":"assistant", "message":{"content":[{"type":"text","text":"Here is an example of a network error: ECONNRESET"}]}}).to_string());
        assert!(output.failure.is_none());
    }
}

#[test]
fn native_sessions_are_read_from_each_adapters_lifecycle_events() {
    for (id, event) in [
        (
            CliId::Codex,
            json!({"type":"thread.started","thread_id":"native"}),
        ),
        (
            CliId::Antigravity,
            json!({"event":"init","conversation_id":"native"}),
        ),
        (
            CliId::Zcode,
            json!({"type":"turn.started","sessionId":"native"}),
        ),
        (
            CliId::Deepseek,
            json!({"type":"session","sessionId":"native"}),
        ),
        (
            CliId::Hermes,
            json!({"type":"system","subtype":"init","session_id":"native"}),
        ),
        (
            CliId::Claude,
            json!({"type":"system","subtype":"init","session_id":"native"}),
        ),
    ] {
        let mut output = ParsedOutput::default();
        output.ingest(id, &event.to_string());
        assert_eq!(output.session_id.as_deref(), Some("native"), "{id:?}");
        for kind in ["assistant", "tool_result", "unknown"] {
            output.ingest(
                id,
                &json!({
                    "type":kind,
                    "thread_id":"foreign",
                    "conversation_id":"foreign",
                    "session_id":"foreign",
                    "sessionId":"foreign"
                })
                .to_string(),
            );
            assert_eq!(
                output.session_id.as_deref(),
                Some("native"),
                "{id:?}: {kind}"
            );
        }
        let mut blank = event.clone();
        for field in ["thread_id", "conversation_id", "session_id", "sessionId"] {
            if blank.get(field).is_some() {
                blank[field] = json!(" ");
            }
        }
        output.ingest(id, &blank.to_string());
        assert_eq!(output.session_id.as_deref(), Some("native"), "{id:?}");
        let mut wrong_field = event;
        for field in ["thread_id", "conversation_id", "session_id", "sessionId"] {
            wrong_field[field] = json!("foreign");
        }
        let expected_field = match id {
            CliId::Codex => "thread_id",
            CliId::Antigravity => "conversation_id",
            CliId::Zcode | CliId::Deepseek => "sessionId",
            CliId::Hermes | CliId::Claude => "session_id",
        };
        wrong_field.as_object_mut().unwrap().remove(expected_field);
        output.ingest(id, &wrong_field.to_string());
        assert_eq!(output.session_id.as_deref(), Some("native"), "{id:?}");
    }
}
#[test]
fn resolved_settings_ignore_blank_values_and_track_observed_changes() {
    let mut output = ParsedOutput::default();
    assert!(!output.set_resolved_model(Some("  ")));
    assert!(!output.set_resolved_reasoning_effort(None));
    assert!(output.set_resolved_model(Some("  actual  ")));
    assert!(output.set_resolved_reasoning_effort(Some(" high\n")));
    assert!(!output.set_resolved_model(Some("actual")));
    assert!(!output.set_resolved_reasoning_effort(Some("   ")));
    assert_eq!(output.resolved_model.as_deref(), Some("actual"));
    assert_eq!(output.resolved_reasoning_effort.as_deref(), Some("high"));
    assert!(output.set_resolved_reasoning_effort(Some("low")));
}
