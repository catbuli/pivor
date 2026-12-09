use super::*;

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
