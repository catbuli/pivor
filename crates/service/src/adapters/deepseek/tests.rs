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
fn stream_effort_updates_without_replacing_a_confirmed_route() {
    let export = String::from_utf8(model_configuration("custom"))
        .unwrap()
        .replace("reasoningEffort: max", "reasoning_effort: low");
    let (patch, settings) = runtime_config(
        export.as_bytes(),
        export.as_bytes(),
        RuntimeProfile::Headless,
        None,
        None,
    )
    .unwrap();
    let patch: Value = serde_yaml_ng::from_slice(&patch).unwrap();
    assert_eq!(patch[0]["config"]["reasoningEffort"], "low");
    assert!(patch[0]["config"].get("reasoning_effort").is_none());
    assert_eq!(settings.model.as_deref(), Some("custom/same-name"));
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
    assert_eq!(output.resolved_model.as_deref(), Some("custom/same-name"));
    assert_eq!(output.resolved_reasoning_effort.as_deref(), Some("high"));
    output.ingest(
        pivor_core::CliId::Deepseek,
        r#"{"type":"session","model":"owner/other-model"}"#,
    );
    assert_eq!(output.resolved_model.as_deref(), Some("custom/same-name"));
}

#[test]
fn stream_can_fill_a_missing_model_and_then_confirm_its_provider() {
    let mut output = ParsedOutput::default();
    ingest_output(&mut output, "session", &json!({"model":"owner/model"}));
    assert_eq!(output.resolved_model.as_deref(), Some("owner/model"));
    assert!(output.resolved_reasoning_effort.is_none());
    ingest_output(
        &mut output,
        "session",
        &json!({"provider":"local/endpoint","model":"owner/model"}),
    );
    assert_eq!(
        output.resolved_model.as_deref(),
        Some("local%2Fendpoint/owner/model")
    );
    assert!(output.resolved_reasoning_effort.is_none());
}

fn model_configuration(provider: &str) -> Vec<u8> {
    let mut entries = MODEL_ENTRIES
        .iter()
        .map(|id| json!({"id":id, "name":format!("@deepseek-ai/{id}"), "config":{}}))
        .collect::<Vec<_>>();
    entries[4]["name"] = json!(LOCAL_CREDENTIALS_PLUGIN);
    entries[0]["config"] = json!({"provider":provider,"model":"same-name","reasoningEffort":"max"});
    entries[1]["config"] = json!({"baseURL":"https://third-party.example/anthropic","apiKeyEnv":"CUSTOM_REFERENCE","models":[{"id":"same-name"}]});
    entries[3]["config"] = json!({"providers":{"custom":{"apiKeyEnv":"THIRD_PARTY_REFERENCE","baseUrl":"https://custom.example","models":[{"id":"same-name"}]}}});
    entries.push(json!({"id":"pivor-mcp","name":"@deepseek-ai/dsh-mcp-client","config":{"serverName":"pivor"}}));
    entries.push(json!({"id":"ui-theme","config":{"theme":"dark"}}));
    serde_yaml_ng::to_string(&entries).unwrap().into_bytes()
}

#[test]
fn model_routes_require_canonical_provider_encoding() {
    for (id, provider, model) in [
        ("local%2Fapi%25/owner/model", "local/api%", "owner/model"),
        ("local%252f/model", "local%2f", "model"),
        ("local/model%2f", "local", "model%2f"),
    ] {
        let route = ModelRoute::parse(id).unwrap();
        assert_eq!(route.provider, provider);
        assert_eq!(route.model, model);
        assert_eq!(route.id(), id);
    }
    for id in ["local%/model", "local%2fapi/model", "local%32/model"] {
        assert_eq!(ModelRoute::parse(id).unwrap_err().code, "invalid_request");
    }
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
    assert_eq!(settings.model.as_deref(), Some("custom/same-name"));
    assert_eq!(settings.reasoning_effort.as_deref(), Some("max"));
    let log = std::fs::read_to_string(pivor_client::app_log::path(dir.path())).unwrap();
    assert!(log.contains("fixture runtime warning"));
    drop(patch);
    let mut config = pivor_core::Settings::default()
        .clis
        .into_iter()
        .find(|config| config.id == pivor_core::CliId::Deepseek)
        .unwrap();
    config.model = Some("deepseek-account/same-name".to_owned());
    let request: StartTaskRequest =
        serde_json::from_value(json!({"cwd":dir.path(),"prompt":"Test","reasoning_effort":"high"}))
            .unwrap();
    let (patch, settings) = write_runtime_config_with_overrides(
        dir.path(),
        &cli,
        &environment,
        dir.path(),
        config.model.as_deref(),
        request.reasoning_effort.as_deref(),
        true,
    )
    .await
    .unwrap();
    let value: Value = serde_yaml_ng::from_slice(&std::fs::read(&patch).unwrap()).unwrap();
    assert_eq!(value[0]["config"]["provider"], "deepseek-account");
    assert_eq!(value[0]["config"]["reasoningEffort"], "high");
    assert_eq!(settings.model, config.model);
    assert_eq!(settings.reasoning_effort, request.reasoning_effort);
    let mut command = Command::new(&cli);
    configure_command(&mut command, &config, &request, Some("session-1"), &patch).unwrap();
    let args = command.as_std().get_args().collect::<Vec<_>>();
    assert_eq!(args[3], patch.as_os_str());
    assert!(
        args.windows(2)
            .any(|pair| pair == ["--session-id", "session-1"])
    );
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
            RuntimeProfile::Headless,
            None,
            None,
        )
        .unwrap();
        assert_eq!(settings.model, Some(format!("{provider}/same-name")));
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
fn headless_overrides_keep_web_effort_only_for_the_same_route() {
    let web = String::from_utf8(model_configuration("custom"))
        .unwrap()
        .replace(
            "reasoningEffort: max",
            "reasoningEffort: max\n    reasoning_effort: low",
        );
    for (model_override, effort_override, provider, model, effort) in [
        (
            Some("other%2Flocal/org/model"),
            Some("high"),
            "other/local",
            "org/model",
            Some("high"),
        ),
        (None, Some("medium"), "custom", "same-name", Some("medium")),
        (
            Some("custom/same-name"),
            None,
            "custom",
            "same-name",
            Some("max"),
        ),
        (Some("custom/other"), None, "custom", "other", None),
        (
            Some("deepseek-account/same-name"),
            None,
            "deepseek-account",
            "same-name",
            None,
        ),
    ] {
        let (patch, settings) = runtime_config(
            web.as_bytes(),
            web.as_bytes(),
            RuntimeProfile::Headless,
            model_override,
            effort_override,
        )
        .unwrap();
        let patch: Value = serde_yaml_ng::from_slice(&patch).unwrap();
        let config = &patch[0]["config"];
        assert_eq!(config["provider"], provider);
        assert_eq!(config["model"], model);
        assert_eq!(
            config.get("reasoningEffort").and_then(Value::as_str),
            effort
        );
        assert_eq!(config.get("reasoningEffort").is_some(), effort.is_some());
        assert!(config.get("reasoning_effort").is_none());
        let default_id = "custom/same-name";
        assert_eq!(
            settings.model.as_deref(),
            model_override.or(Some(default_id))
        );
        assert_eq!(settings.reasoning_effort.as_deref(), effort);
    }
    let error = runtime_config(
        web.as_bytes(),
        web.as_bytes(),
        RuntimeProfile::Headless,
        Some("same-name"),
        None,
    )
    .unwrap_err();
    assert_eq!(error.code, "invalid_request");
    assert!(error.message.contains("provider/model"));
}

#[test]
fn headless_omits_unconfigured_effort_so_native_resume_can_inherit_it() {
    let web = model_configuration("custom");
    let (patch, settings) = runtime_config(
        &web,
        &web,
        RuntimeProfile::HeadlessResume,
        Some("custom/same-name"),
        None,
    )
    .unwrap();
    let patch: Value = serde_yaml_ng::from_slice(&patch).unwrap();
    assert!(patch[0]["config"].get("reasoningEffort").is_none());
    assert!(settings.reasoning_effort.is_none());
}

const ACP_ENTRIES: &str = r#"- id: acp
  name: '@deepseek-ai/dsh-acp'
  config:
    provider: unrelated
    model: different
    clientSetting: !!js process.env.CLIENT_SETTING
- id: session-persistence-jsonl
  name: '@deepseek-ai/dsh-session-persistence-jsonl'
  config:
    root: !!js dshHomePath('sessions')
    compression: none
- id: storage-json
  name: '@deepseek-ai/dsh-storage-json'
  config:
    root: !!js dshHomePath('storages')
- id: session-query-sqlite
  name: '@deepseek-ai/dsh-session-query-sqlite'
  config:
    path: ':memory:'
- id: session-title-llm
  name: '@deepseek-ai/dsh-session-title-first-prompt-llm'
"#;

#[test]
fn acp_discovery_writes_a_patch_with_the_web_route_and_isolated_storage() {
    let dir = tempfile::tempdir().unwrap();
    let web = model_configuration("private/provider%");
    let acp = format!(
        "{}{ACP_ENTRIES}",
        String::from_utf8(model_configuration("other")).unwrap()
    );
    let isolation_dir = dir.path().join("session storage");
    let (contents, settings) = runtime_config(
        &web,
        acp.as_bytes(),
        RuntimeProfile::AcpDiscovery {
            isolation_dir: &isolation_dir,
        },
        None,
        None,
    )
    .unwrap();
    assert_eq!(
        settings.model.as_deref(),
        Some("private%2Fprovider%25/same-name")
    );
    assert_eq!(settings.reasoning_effort.as_deref(), Some("max"));
    let contents = String::from_utf8(contents).unwrap();
    assert!(contents.contains("!!js process.env.CLIENT_SETTING"));
    assert!(!contents.contains("dshHomePath"));
    let patch: Vec<Value> = serde_yaml_ng::from_str(&contents).unwrap();
    assert_eq!(patch.len(), MODEL_ENTRIES.len() + 5);
    let config = |id| &patch.iter().find(|entry| entry["id"] == id).unwrap()["config"];
    assert_eq!(
        config("agent-default-model")["provider"],
        "private/provider%"
    );
    assert_eq!(config("acp")["provider"], "private/provider%");
    assert_eq!(config("acp")["model"], "same-name");
    let acp_entry = patch.iter().find(|entry| entry["id"] == "acp").unwrap();
    assert_eq!(
        acp_entry["inject"],
        serde_yaml_ng::to_value(["acpAppStartup", "credentials", "deepseekAccount"]).unwrap()
    );
    assert_eq!(
        config("session-persistence-jsonl")["root"],
        isolation_dir.join("sessions").to_str().unwrap()
    );
    assert_eq!(config("session-persistence-jsonl")["compression"], "none");
    assert_eq!(
        config("storage-json")["root"],
        isolation_dir.join("storages").to_str().unwrap()
    );
    assert_eq!(config("session-query-sqlite")["path"], ":memory:");
    for id in ["session-query-sqlite", "session-title-llm"] {
        assert_eq!(
            patch.iter().find(|entry| entry["id"] == id).unwrap()["disabled"],
            true
        );
    }
    let original: Value = serde_yaml_ng::from_slice(&web).unwrap();
    assert_eq!(config("llm-pi-ai"), &original[3]["config"]);
}

#[test]
fn acp_discovery_rejects_external_credential_storage() {
    let directory = tempfile::tempdir().unwrap();
    for field in ["path", "dshHome"] {
        let config = String::from_utf8(model_configuration("custom")).unwrap();
        let mut web: Value = serde_yaml_ng::from_str(&config).unwrap();
        web[4]["config"][field] = Value::String("/native-credentials".into());
        let web = serde_yaml_ng::to_string(&web).unwrap();
        let acp = format!("{config}{ACP_ENTRIES}");
        let error = runtime_config(
            web.as_bytes(),
            acp.as_bytes(),
            RuntimeProfile::AcpDiscovery {
                isolation_dir: directory.path(),
            },
            None,
            None,
        )
        .unwrap_err();
        assert_eq!(error.code, "model_query_failed");
    }
}

#[test]
fn acp_discovery_rejects_missing_duplicate_disabled_and_incompatible_plugins() {
    let web = String::from_utf8(model_configuration("custom")).unwrap();
    let acp = format!("{web}{ACP_ENTRIES}");
    let dir = tempfile::tempdir().unwrap();
    for (invalid, id) in [
        (acp.replace("- id: acp\n", "- id: another-acp\n"), "acp"),
        (
            format!("{acp}- id: acp\n  name: '@deepseek-ai/dsh-acp'\n"),
            "acp",
        ),
        (
            acp.replace("- id: acp\n", "- id: acp\n  disabled: true\n"),
            "ACP",
        ),
        (acp.replace("@deepseek-ai/dsh-acp", "other-plugin"), "acp"),
        (
            acp.replace("@deepseek-ai/dsh-storage-json", "other-plugin"),
            "storage-json",
        ),
        (
            acp.replace("@deepseek-ai/llm-pi-ai", "other-plugin"),
            "llm-pi-ai",
        ),
    ] {
        let error = runtime_config(
            web.as_bytes(),
            invalid.as_bytes(),
            RuntimeProfile::AcpDiscovery {
                isolation_dir: dir.path(),
            },
            None,
            None,
        )
        .unwrap_err();
        assert_eq!(error.code, "deepseek_config_error");
        assert!(error.message.contains(id), "{}", error.message);
    }
}

#[test]
fn preserves_native_expressions_and_rejects_incomplete_or_incompatible_exports() {
    let web = String::from_utf8(model_configuration("deepseek-official")).unwrap();
    let web = web.replace("CUSTOM_REFERENCE", "!!js process.env.CUSTOM_REFERENCE");
    let build = |web: &str, target: &str, model_override| {
        runtime_config(
            web.as_bytes(),
            target.as_bytes(),
            RuntimeProfile::Headless,
            model_override,
            None,
        )
    };
    let (patch, _) = build(&web, &web, Some("custom/org/model")).unwrap();
    let text = std::str::from_utf8(&patch).unwrap();
    assert!(text.contains("!!js process.env.CUSTOM_REFERENCE"));
    let after: Value = serde_yaml_ng::from_slice(&patch).unwrap();
    let before: Value = serde_yaml_ng::from_str(&web).unwrap();
    assert_eq!(before[1]["config"], after[1]["config"]);
    assert_eq!(before[3]["config"], after[3]["config"]);
    for invalid in ["[]", "{}", "- null", "- id: broken\n  config: ["] {
        assert_eq!(
            build(invalid, &web, None).unwrap_err().code,
            "deepseek_config_error"
        );
    }
    let mismatched = web.replace("@deepseek-ai/llm-deepseek", "other-plugin");
    assert!(build(&web, &mismatched, None).is_err());
    let duplicate = format!("{web}\n- id: agent-default-model\n  name: duplicate\n");
    assert!(build(&duplicate, &web, None).is_err());
    assert!(build(&web, &duplicate, None).is_err());
    let missing = web.replace("provider: deepseek-official", "provider: ''");
    assert!(build(&missing, &web, None).is_err());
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
