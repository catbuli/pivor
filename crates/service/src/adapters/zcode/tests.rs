use super::*;
use crate::adapters::CliLoginError;
use bundled::parse_login_receipt;
use pivor_core::CliId;

#[test]
fn writes_complete_personal_provider_config_with_only_the_plan_model_selection() {
    let config: Value = serde_json::from_slice(&provider_override(
        "account:zai-individual-coding-plan",
        "GLM-5.3",
        Some("high"),
    ))
    .unwrap();
    assert_eq!(
        config,
        json!({
            "schemaVersion": 1,
            "config": {
                "providerConfigRules": { "providerRules": [] },
                "modelConfigRules": { "providerModelRules": [], "manualProviderModelRules": [] },
                "defaultModelSelection": {
                    "providerId": "account:zai-individual-coding-plan",
                    "modelId": "GLM-5.3",
                    "options": { "reasoningLevel": "high" }
                }
            }
        })
    );
}

#[tokio::test]
async fn account_provider_comes_from_oauth_records_independently_of_the_default_model() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("credentials.json");
    assert_eq!(read_account_provider(&path).await.unwrap(), None);
    for (records, provider) in [
        (json!({"other-key": "opaque"}), None),
        (
            json!({"oauth:bigmodel:access_token": "opaque"}),
            Some("bigmodel"),
        ),
        (json!({"oauth:zai:access_token": "opaque"}), Some("zai")),
    ] {
        std::fs::write(&path, records.to_string()).unwrap();
        assert_eq!(read_account_provider(&path).await.unwrap(), provider);
    }
    std::fs::write(
        &path,
        r#"{"oauth:zai:access_token":"opaque","oauth:bigmodel:access_token":"opaque"}"#,
    )
    .unwrap();
    assert!(read_account_provider(&path).await.is_err());
}

#[tokio::test]
async fn reads_only_the_configured_model_from_zcode_provider_settings() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("provider_config.json");
    assert_eq!(read_default_model(&path).await.unwrap(), None);
    let write = |value: Value| std::fs::write(&path, value.to_string()).unwrap();
    write(json!({"schemaVersion": 1, "config": {}}));
    assert_eq!(read_default_model(&path).await.unwrap(), None);
    write(json!({
        "schemaVersion": 1,
        "config": {
            "defaultModelSelection": {
                "providerId": "account:bigmodel-individual-coding-plan",
                "modelId": "GLM-5.4"
            },
            "providerConfigRules": {"secret": "unused"}
        }
    }));
    assert_eq!(
        read_default_model(&path).await.unwrap().as_deref(),
        Some("account:bigmodel-individual-coding-plan/GLM-5.4")
    );
    write(json!({"schemaVersion": 2, "config": {}}));
    assert!(read_default_model(&path).await.is_err());
    write(json!({
        "schemaVersion": 1,
        "config": {
            "defaultModelSelection": {"providerId": "private/url", "modelId": "GLM-5.4"}
        }
    }));
    assert!(read_default_model(&path).await.is_err());
}

#[test]
fn login_requires_the_selected_personal_plan_and_only_returns_the_model() {
    let mut receipt = json!({
        "status":"ready",
        "provider":"bigmodel",
        "model":"account:bigmodel-individual-coding-plan/GLM-5.4",
        "user":{"name":"private"},
        "credentialsPath":"private",
        "configPath":"private"
    });
    let result = parse_login_receipt(receipt.to_string().as_bytes(), "bigmodel").unwrap();
    assert_eq!(
        serde_json::to_value(result).unwrap(),
        json!({"model":"GLM-5.4"})
    );
    for (key, value) in [
        ("status", "pending"),
        ("provider", "zai"),
        ("model", "account:bigmodel-team-coding-plan/GLM-5.4"),
        ("model", "account:zai-individual-coding-plan/GLM-5.4"),
        ("model", "account:bigmodel-individual-coding-plan/"),
        (
            "model",
            "account:bigmodel-individual-coding-plan/https://private",
        ),
        ("model", "personal/GLM-5.4"),
    ] {
        let original = receipt[key].take();
        receipt[key] = json!(value);
        assert!(matches!(
            parse_login_receipt(receipt.to_string().as_bytes(), "bigmodel"),
            Err(CliLoginError::InvalidResponse)
        ));
        receipt[key] = original;
    }
    assert!(parse_login_receipt(b"not JSON", "zai").is_err());
}

#[test]
fn classifies_zcode_turn_authentication_errors_without_treating_other_failures_as_expiry() {
    for error in [
        json!({"code":"project_token_login_required","message":"Login required"}),
        json!({"message":"Model creation failed","underlyingErrorMessage":"Standalone Account Provider 凭据已经失效: account:bigmodel-individual-coding-plan"}),
        json!({"message":"Provider rejected the credential","attribution":{"statusCode":401}}),
        json!({"message":"Z.AI rejected the login credential. Run zcode login zai to sign in again."}),
    ] {
        for result in [
            r#"{"type":"result","projection":{"status":"error"}}"#,
            r#"{"type":"result","is_error":true,"error":"Turn failed"}"#,
            r#"{"type":"result","result":{"success":false,"error":"Turn failed"}}"#,
        ] {
            let mut output = ParsedOutput::default();
            output.ingest(
                CliId::Zcode,
                &json!({"type":"turn.failed","payload":{"error":error}}).to_string(),
            );
            output.ingest(CliId::Zcode, result);
            let failure = output.failure_detail.unwrap();
            assert_eq!(failure.category, TaskFailureCategory::Authentication);
            assert_eq!(failure.message, error["message"].as_str().unwrap());
            assert!(output.completed);
        }
    }

    let mut output = ParsedOutput::default();
    output.ingest(
        CliId::Zcode,
        r#"{"type":"turn.failed","payload":{"error":{"message":"Network error","attribution":{"statusCode":503}}}}"#,
    );
    assert!(output.failure_detail.is_none());
}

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
    assert!(output.steps.is_empty());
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
        assert!(output.steps.is_empty());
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
    use crate::adapters::build_command;
    use std::ffi::OsStr;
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
    let injected_provider = |command: &Command| {
        command
            .as_std()
            .get_envs()
            .find(|(name, _)| *name == "ZCODE_BUILTIN_PROVIDER_CONFIG_FILE")
            .and_then(|(_, value)| value.map(OsStr::to_os_string))
    };
    let command = build_command(CliId::Zcode, &launcher);
    let expected = std::env::var_os("ZCODE_BUILTIN_PROVIDER_CONFIG_FILE")
        .is_none()
        .then(|| provider.canonicalize().unwrap().into_os_string());
    assert_eq!(injected_provider(&command), expected);
    std::fs::remove_file(&provider).unwrap();
    assert!(injected_provider(&build_command(CliId::Zcode, &launcher)).is_none());
}

#[cfg(target_os = "macos")]
#[test]
fn launches_the_bundled_cli_with_the_bundled_runtime_and_preload() {
    use crate::adapters::build_command;
    use std::ffi::OsStr;
    use std::os::unix::fs::symlink;

    let directory = tempfile::tempdir().unwrap();
    let contents = directory.path().join("ZCode.app/Contents");
    let runtime = contents.join("MacOS/ZCode");
    let archive = contents.join("Resources/app.asar");
    let entry = contents.join("Resources/glm/zcode.cjs");
    for file in [&runtime, &archive, &entry] {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, []).unwrap();
    }
    let launcher = directory.path().join("zcode");
    symlink(&entry, &launcher).unwrap();
    let mut command = build_command(CliId::Zcode, &launcher);
    command.args(["login", "bigmodel"]);
    let command = command.as_std();
    assert_eq!(command.get_program(), runtime.canonicalize().unwrap());
    assert_eq!(
        command
            .get_envs()
            .find(|(name, _)| *name == "ELECTRON_RUN_AS_NODE"),
        Some((OsStr::new("ELECTRON_RUN_AS_NODE"), Some(OsStr::new("1")))),
    );
    let args: Vec<_> = command.get_args().collect();
    assert_eq!(args[0], "--import");
    assert!(
        args[1]
            .to_str()
            .unwrap()
            .starts_with("data:text/javascript,")
    );
    assert_eq!(args[2], entry.canonicalize().unwrap());
    assert_eq!(&args[3..], &["login", "bigmodel"]);

    std::fs::remove_file(archive).unwrap();
    assert_eq!(
        build_command(CliId::Zcode, &launcher)
            .as_std()
            .get_program(),
        launcher
    );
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
