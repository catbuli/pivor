use super::*;
use pivor_core::{ExecutionStepKind, ExecutionStepState};

#[test]
fn classifies_tools_and_summarizes_structured_and_serialized_arguments() {
    for (tool, field, payload, kind, detail) in [
        (
            "read_file",
            "args",
            json!({"path":"src/main.rs"}),
            ExecutionStepKind::FileRead,
            "src/main.rs",
        ),
        (
            "run_command",
            "input",
            json!({"command":"  cargo\tcheck  "}),
            ExecutionStepKind::Command,
            "cargo check",
        ),
        (
            "mcp__local__lookup",
            "arguments",
            json!(r#"{"url":"https://example.com"}"#),
            ExecutionStepKind::McpTool,
            "https://example.com",
        ),
    ] {
        let mut value = json!({"tool":tool,"callId":"call-1"});
        value[field] = payload;
        let steps = execution_steps("tool_call", &value);
        assert_eq!(steps[0].id.as_deref(), Some("call-1"));
        assert_eq!(steps[0].kind, Some(kind));
        assert_eq!(steps[0].detail.as_deref(), Some(detail));
    }
    let steps = execution_steps("tool_result", &json!({"callId":"call-1","error":"failed"}));
    assert_eq!(steps[0].state, ExecutionStepState::Failed);
    assert_eq!(steps[0].detail, None);

    let steps = execution_steps("text", &json!({"text":"检查\n完成"}));
    assert_eq!(steps[0].kind, Some(ExecutionStepKind::Message));
    assert_eq!(steps[0].detail.as_deref(), Some("检查 完成"));
}

#[test]
fn bounds_utf8_titles_and_details_and_omits_blank_details() {
    let steps = execution_steps(
        "tool_call",
        &json!({"tool":"界".repeat(100),"input":{"query":"   a\t 文".to_owned() + &"文".repeat(100)}}),
    );
    assert_eq!(steps[0].kind, Some(ExecutionStepKind::Tool));
    assert!(steps[0].title.len() <= 160);
    assert!(steps[0].title.len() > 157);
    let detail = steps[0].detail.as_deref().unwrap();
    assert!(detail.len() <= 240);
    assert!(detail.len() > 237);
    assert!(detail.starts_with("a 文"));

    let steps = execution_steps("text", &json!({"text":" \n\t "}));
    assert_eq!(steps[0].detail, None);
}

#[test]
fn stream_settings_can_replace_runtime_configuration_defaults() {
    let export = String::from_utf8(model_configuration("custom"))
        .unwrap()
        .replace("reasoningEffort: max", "reasoning_effort: low");
    let (_, settings) = runtime_config(export.as_bytes(), export.as_bytes()).unwrap();
    assert_eq!(settings.model.as_deref(), Some("same-name"));
    assert_eq!(settings.reasoning_effort.as_deref(), Some("low"));
    let mut output = ParsedOutput {
        resolved_model: settings.model,
        resolved_reasoning_effort: settings.reasoning_effort,
        ..Default::default()
    };
    output.ingest(
        pivor_core::CliId::Deepseek,
        r#"{"type":"session","model":"actual","reasoningEffort":"high"}"#,
    );
    assert_eq!(output.resolved_model.as_deref(), Some("actual"));
    assert_eq!(output.resolved_reasoning_effort.as_deref(), Some("high"));
}

fn model_configuration(provider: &str) -> Vec<u8> {
    let mut entries = MODEL_ENTRIES
        .iter()
        .map(|id| json!({"id":id, "name":format!("@deepseek-ai/{id}"), "config":{}}))
        .collect::<Vec<_>>();
    entries[0]["config"] = json!({"provider":provider,"model":"same-name","reasoningEffort":"max"});
    entries[1]["config"] = json!({"baseURL":"https://third-party.example/anthropic","apiKeyEnv":"CUSTOM_REFERENCE","models":[{"id":"same-name"}]});
    entries[3]["config"] = json!({"providers":{"custom":{"apiKeyEnv":"THIRD_PARTY_REFERENCE","baseUrl":"https://custom.example","models":[{"id":"same-name"}]}}});
    entries.push(json!({"id":"pivor-mcp","name":"@deepseek-ai/dsh-mcp-client","config":{"serverName":"pivor"}}));
    entries.push(json!({"id":"ui-theme","config":{"theme":"dark"}}));
    serde_yaml_ng::to_string(&entries).unwrap().into_bytes()
}

#[cfg(unix)]
#[tokio::test]
async fn runtime_warnings_are_logged_while_native_configuration_diagnostics_still_fail() {
    use crate::service_log::{CURRENT, ServiceLog};
    use std::{os::unix::fs::PermissionsExt, sync::Arc};

    let dir = tempfile::tempdir().unwrap();
    let cli = dir.path().join("exporter");
    std::fs::write(
        &cli,
        "#!/bin/sh\n/bin/cat config.yml\n/bin/cat diagnostics.txt >&2\n",
    )
    .unwrap();
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(dir.path().join("config.yml"), model_configuration("custom")).unwrap();
    std::fs::write(
        dir.path().join("diagnostics.txt"),
        "(node:1) ExperimentalWarning: fixture runtime warning\n",
    )
    .unwrap();
    let environment = ExecutableEnvironment::from_paths([PathBuf::from("/usr/bin")]);
    let log = Arc::new(ServiceLog::new(dir.path().to_path_buf()));
    let (patch, settings) = CURRENT
        .scope(
            log,
            write_runtime_config(dir.path(), &cli, &environment, dir.path()),
        )
        .await
        .unwrap();
    let value: Value = serde_yaml_ng::from_slice(&std::fs::read(&patch).unwrap()).unwrap();
    assert_eq!(value[0]["config"]["provider"], "custom");
    assert_eq!(settings.model.as_deref(), Some("same-name"));
    assert_eq!(settings.reasoning_effort.as_deref(), Some("max"));
    let log = std::fs::read_to_string(pivor_client::app_log::path(dir.path())).unwrap();
    assert!(log.contains("fixture runtime warning"));
    drop(patch);
    for diagnostics in [
        "dsh: [/fixture/cordis.patch.yml] patch: name mismatch for llm-deepseek, skipping\n",
        "dsh: skipping profile bundle fixture: incompatible version\n",
        "patch: entry llm-deepseek not found\n",
    ] {
        std::fs::write(dir.path().join("diagnostics.txt"), diagnostics).unwrap();
        let error = write_runtime_config(dir.path(), &cli, &environment, dir.path())
            .await
            .unwrap_err();
        assert_eq!(error.code, "deepseek_config_error");
        assert!(error.message.contains(diagnostics.trim()));
    }
    std::fs::write(dir.path().join("diagnostics.txt"), "runtime warning\n").unwrap();
    std::fs::write(dir.path().join("config.yml"), "not valid configuration").unwrap();
    assert!(
        write_runtime_config(dir.path(), &cli, &environment, dir.path())
            .await
            .is_err()
    );
}

#[test]
fn follows_the_selected_provider_with_its_complete_native_configuration() {
    for provider in ["deepseek-official", "deepseek-account", "custom"] {
        let web = model_configuration(provider);
        let mut headless: Value = serde_yaml_ng::from_slice(&web).unwrap();
        headless[0]["config"] =
            serde_yaml_ng::to_value(json!({"provider":"unrelated","model":"other"})).unwrap();
        let (patch, settings) = runtime_config(
            &web,
            serde_yaml_ng::to_string(&headless).unwrap().as_bytes(),
        )
        .unwrap();
        assert_eq!(settings.model.as_deref(), Some("same-name"));
        assert_eq!(settings.reasoning_effort.as_deref(), Some("max"));
        let patch: Value = serde_yaml_ng::from_slice(&patch).unwrap();
        let web: Value = serde_yaml_ng::from_slice(&web).unwrap();
        assert_eq!(patch.as_sequence().unwrap().len(), MODEL_ENTRIES.len());
        for index in 0..4 {
            assert_eq!(patch[index]["config"], web[index]["config"]);
        }
        for index in 4..7 {
            assert_eq!(patch[index]["disabled"], false);
        }
    }
}

#[test]
fn preserves_native_expressions_and_rejects_incomplete_or_incompatible_exports() {
    let web = String::from_utf8(model_configuration("deepseek-official")).unwrap();
    let web = web.replace("CUSTOM_REFERENCE", "!!js process.env.CUSTOM_REFERENCE");
    let (patch, _) = runtime_config(web.as_bytes(), web.as_bytes()).unwrap();
    let text = std::str::from_utf8(&patch).unwrap();
    assert!(text.contains("!!js process.env.CUSTOM_REFERENCE"));
    let after: Value = serde_yaml_ng::from_slice(&patch).unwrap();
    let before: Value = serde_yaml_ng::from_str(&web).unwrap();
    assert_eq!(before[1]["config"], after[1]["config"]);
    for invalid in ["[]", "{}", "- null", "- id: broken\n  config: ["] {
        assert_eq!(
            runtime_config(invalid.as_bytes(), web.as_bytes())
                .unwrap_err()
                .code,
            "deepseek_config_error"
        );
    }
    let mismatched = web.replace("@deepseek-ai/llm-deepseek", "other-plugin");
    assert!(runtime_config(web.as_bytes(), mismatched.as_bytes()).is_err());
    let duplicate = format!("{web}\n- id: agent-default-model\n  name: duplicate\n");
    assert!(runtime_config(duplicate.as_bytes(), web.as_bytes()).is_err());
    let missing = web.replace("provider: deepseek-official", "provider: ''");
    assert!(runtime_config(missing.as_bytes(), web.as_bytes()).is_err());
}

fn server() -> serde_json::Value {
    json!({"command":"/path with spaces/pivor","args":["--data-dir","/data","mcp"]})
}

#[test]
fn preserves_other_patches_and_tagged_expressions_and_installs_idempotently() {
    let original = b"- id: custom\n  config:\n    value: !!js process.cwd()\n- insert:\n    - id: other\n      name: other-plugin\n";
    let (installed, changed) = merge_mcp_config(original, &server(), false).unwrap();
    assert!(changed);
    let before: Value = serde_yaml_ng::from_slice(original).unwrap();
    let after: Value = serde_yaml_ng::from_slice(&installed).unwrap();
    assert!(
        std::str::from_utf8(&installed)
            .unwrap()
            .contains("!!js process.cwd()")
    );
    assert_eq!(before[0], after[0]);
    assert_eq!(before[1], after[1]);
    assert_eq!(
        after[2]["insert"][0],
        serde_yaml_ng::to_value(json!({
            "id": "pivor-mcp",
            "name": "@deepseek-ai/dsh-mcp-client",
            "config": {
                "serverName": "pivor",
                "transport": "stdio",
                "command": "/path with spaces/pivor",
                "args": ["--data-dir", "/data", "mcp"],
            },
        }))
        .unwrap()
    );
    assert_eq!(
        merge_mcp_config(&installed, &server(), false).unwrap(),
        (installed, false)
    );
}

#[test]
fn rejects_conflicts_invalid_and_duplicate_entries() {
    for invalid in [
        "{}",
        "- null",
        "- insert: {}",
        "- id: [broken",
        "- insert:\n    - id: pivor-mcp\n      config: {}",
        "- insert:\n    - id: pivor-mcp\n      name: other-plugin\n      config: {}",
        "- insert:\n    - id: other\n      name: other-plugin\n      config:\n        serverName: pivor\n",
    ] {
        for replace in [false, true] {
            assert_eq!(
                merge_mcp_config(invalid.as_bytes(), &server(), replace)
                    .unwrap_err()
                    .code,
                "invalid_config"
            );
        }
    }
    let original = b"- insert:\n    - id: pivor-mcp\n      name: '@deepseek-ai/dsh-mcp-client'\n      config:\n        serverName: pivor\n        command: custom\n";
    assert_eq!(
        merge_mcp_config(original, &server(), false)
            .unwrap_err()
            .code,
        "mcp_conflict"
    );
    let (installed, changed) = merge_mcp_config(original, &server(), true).unwrap();
    assert!(changed);
    assert!(!merge_mcp_config(&installed, &server(), false).unwrap().1);
    let duplicate = [original.as_slice(), original.as_slice()].concat();
    assert_eq!(
        merge_mcp_config(&duplicate, &server(), true)
            .unwrap_err()
            .code,
        "invalid_config"
    );
}

#[test]
fn upgrades_legacy_plugin_only_when_replacement_is_requested() {
    let desired = json!({
        "serverName": "pivor",
        "transport": "stdio",
        "command": "/path with spaces/pivor",
        "args": ["--data-dir", "/data", "mcp"],
    });
    for command in ["/path with spaces/pivor", "custom"] {
        let mut config = desired.clone();
        config["command"] = json!(command);
        let original = serde_yaml_ng::to_string(&json!([{
            "insert": [{
                "id": "other",
                "name": "@deepseek-ai/dsh-mcp-manager/server",
                "config": {"serverName": "other", "command": "keep"},
            }, {
                "id": "pivor-mcp",
                "name": "@deepseek-ai/dsh-mcp-manager/server",
                "config": config,
            }],
        }]))
        .unwrap();
        assert_eq!(
            merge_mcp_config(original.as_bytes(), &server(), false)
                .unwrap_err()
                .code,
            "mcp_conflict"
        );
        let (installed, changed) = merge_mcp_config(original.as_bytes(), &server(), true).unwrap();
        assert!(changed);
        let before: Value = serde_yaml_ng::from_str(&original).unwrap();
        let after: Value = serde_yaml_ng::from_slice(&installed).unwrap();
        assert_eq!(after[0]["insert"][0], before[0]["insert"][0]);
        assert_eq!(after[0]["insert"][1]["id"], "pivor-mcp");
        assert_eq!(after[0]["insert"][1]["name"], "@deepseek-ai/dsh-mcp-client");
        assert_eq!(
            after[0]["insert"][1]["config"],
            serde_yaml_ng::to_value(&desired).unwrap()
        );
        assert_eq!(
            merge_mcp_config(&installed, &server(), false).unwrap(),
            (installed, false)
        );
    }
}

#[test]
fn replaces_an_existing_manager_server_without_changing_siblings() {
    let original = b"- id: mcp-manager\n  config:\n    servers:\n      other:\n        transport: stdio\n        command: keep\n      pivor:\n        transport: stdio\n        command: old\n";
    assert_eq!(
        merge_mcp_config(original, &server(), false)
            .unwrap_err()
            .code,
        "mcp_conflict"
    );
    let (installed, changed) = merge_mcp_config(original, &server(), true).unwrap();
    assert!(changed);
    let after: Value = serde_yaml_ng::from_slice(&installed).unwrap();
    assert_eq!(after[0]["config"]["servers"]["other"]["command"], "keep");
    assert_eq!(
        after[0]["config"]["servers"]["pivor"]["command"],
        "/path with spaces/pivor"
    );
    assert!(!merge_mcp_config(&installed, &server(), false).unwrap().1);
}

#[test]
fn installs_the_skill_next_to_the_web_profile_patch() {
    let home = Path::new("/clients");
    let root = home.join(".dsh");
    assert_eq!(root, home.join(".dsh"));
    assert!(mcp_config_path(&root).starts_with(&root));
    let files = plugin_files(&root);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].id, "plugin_skill");
    assert!(!files[0].label.is_empty());
    assert_eq!(files[0].path, root.join("skills/pivor/SKILL.md"));
    let contents = std::str::from_utf8(&files[0].contents).unwrap();
    assert!(contents.starts_with("---\nname: pivor\n"));
    assert!(contents.contains("mcp__pivor__"));
    assert!(contents.contains("task_start"));
    assert!(contents.contains("task_resume"));
    assert!(contents.contains(PLUGIN_VERSION));
    assert!(!contents.contains("{{SKILL_VERSION}}"));
}
