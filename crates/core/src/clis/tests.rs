use super::*;

#[test]
fn inactivity_settings_distinguish_legacy_defaults_from_explicit_null() {
    let legacy = serde_json::json!({"clis": [], "agents": [], "workspaces": []});
    for settings in [Settings::default(), serde_json::from_value(legacy).unwrap()] {
        assert_eq!(settings.task_inactivity_timeout_secs, Some(1800));
        assert_eq!(settings.task_inactivity_warning_secs, Some(300));
    }
    let disabled = Settings {
        task_inactivity_timeout_secs: None,
        task_inactivity_warning_secs: None,
        ..Settings::default()
    };
    let value = serde_json::to_value(disabled).unwrap();
    let saved: Settings = serde_json::from_value(value).unwrap();
    assert_eq!(saved.task_inactivity_timeout_secs, None);
    assert_eq!(saved.task_inactivity_warning_secs, None);
}

#[test]
fn settings_require_explicit_agents_and_reject_unknown_agent_fields() {
    let mut value = serde_json::to_value(Settings::default()).unwrap();
    assert_eq!(value["agents"], serde_json::json!([]));
    value.as_object_mut().unwrap().remove("agents");
    assert!(serde_json::from_value::<Settings>(value.clone()).is_err());
    value["agents"] = serde_json::json!([{
        "id": "agt_review",
        "name": "Review",
        "cli_id": "codex",
        "enabled": true
    }]);
    let settings: Settings = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(settings.agents[0].id.0, "agt_review");
    value["agents"][0]["executable"] = serde_json::json!("custom");
    assert!(serde_json::from_value::<Settings>(value).is_err());
}

#[test]
fn legacy_settings_default_to_no_automatic_review_or_sandbox_grants() {
    let mut value = serde_json::to_value(Settings::default()).unwrap();
    for cli in value["clis"].as_array_mut().unwrap() {
        let cli = cli.as_object_mut().unwrap();
        cli.remove("auto_review");
        cli.remove("codex_sandbox");
        cli.remove("antigravity_sandbox");
        cli.remove("deepseek_sandbox");
    }
    let settings: Settings = serde_json::from_value(value).unwrap();
    for cli in settings.clis {
        assert!(!cli.auto_review);
        assert_eq!(cli.codex_sandbox, CodexSandboxConfig::default());
        assert_eq!(cli.antigravity_sandbox, AntigravitySandboxConfig::default());
        assert_eq!(cli.deepseek_sandbox, DeepseekSandboxConfig::default());
    }
}

#[test]
fn legacy_capabilities_default_to_no_automatic_review() {
    let legacy = serde_json::json!({
        "structured_output": true,
        "cancellation": true,
        "resume": true,
        "interactive_approval": true,
        "model_override": true,
        "reasoning_override": false,
        "reasoning_efforts": []
    });
    let capabilities: CliCapabilities = serde_json::from_value(legacy).unwrap();
    assert!(capabilities.interactive_approval);
    assert!(!capabilities.auto_review);
}

#[test]
fn model_requests_without_a_model_keep_legacy_defaults() {
    let legacy = serde_json::json!({"cli_id": "deepseek"});
    let request: CliModelsRequest = serde_json::from_value(legacy).unwrap();
    assert_eq!(request.cli_id, CliId::Deepseek);
    assert!(!request.refresh);
    assert_eq!(request.model, None);
    let legacy = serde_json::json!({
        "cli_id": "deepseek",
        "executable": "dsh"
    });
    let request: DiscoverCliModelsRequest = serde_json::from_value(legacy).unwrap();
    assert_eq!(request.cli_id, CliId::Deepseek);
    assert_eq!(request.executable, "dsh");
    assert!(!request.refresh);
    assert_eq!(request.model, None);
    let selected = serde_json::json!({"cli_id": "deepseek", "model": "deepseek-v4"});
    let request: CliModelsRequest = serde_json::from_value(selected).unwrap();
    assert_eq!(request.model.as_deref(), Some("deepseek-v4"));
}

#[test]
fn legacy_model_catalogs_deserialize_without_reasoning_efforts_known() {
    let legacy = serde_json::json!({
        "cli_id": "deepseek",
        "models": [{
            "id": "deepseek-v4",
            "name": "DeepSeek V4",
            "reasoning_efforts": [],
            "default_reasoning_effort": null
        }],
        "default_model": "deepseek-v4",
        "reasoning_efforts": [],
        "model_override": false,
        "reasoning_override": false,
        "model_list_supported": true,
        "detail": "legacy"
    });
    let catalog: CliModelCatalog = serde_json::from_value(legacy).unwrap();
    assert_eq!(catalog.models[0].reasoning_efforts_known, None);
    let model = CliModel {
        id: "deepseek-v4".into(),
        name: "DeepSeek V4".into(),
        reasoning_efforts: vec!["high".into()],
        default_reasoning_effort: None,
        reasoning_efforts_known: Some(false),
    };
    let serialized = serde_json::to_value(model).unwrap();
    let restored: CliModel = serde_json::from_value(serialized).unwrap();
    assert_eq!(restored.reasoning_efforts_known, Some(false));
}
