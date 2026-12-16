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
fn legacy_settings_keep_sandbox_network_and_extra_writes_disabled() {
    let mut value = serde_json::to_value(Settings::default()).unwrap();
    for cli in value["clis"].as_array_mut().unwrap() {
        cli.as_object_mut().unwrap().remove("codex_sandbox");
    }
    let settings: Settings = serde_json::from_value(value).unwrap();
    assert!(
        settings
            .clis
            .iter()
            .all(|cli| cli.codex_sandbox == CodexSandboxConfig::default())
    );
}
