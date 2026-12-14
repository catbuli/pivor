use super::*;

#[test]
fn inactivity_settings_distinguish_legacy_defaults_from_explicit_null() {
    let legacy = serde_json::json!({"agents": [], "workspaces": []});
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
fn legacy_settings_keep_sandbox_network_and_extra_writes_disabled() {
    let mut value = serde_json::to_value(Settings::default()).unwrap();
    for agent in value["agents"].as_array_mut().unwrap() {
        agent.as_object_mut().unwrap().remove("codex_sandbox");
    }
    let settings: Settings = serde_json::from_value(value).unwrap();
    assert!(
        settings
            .agents
            .iter()
            .all(|agent| agent.codex_sandbox == CodexSandboxConfig::default())
    );
}
