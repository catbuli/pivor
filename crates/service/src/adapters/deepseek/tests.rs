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
        headless_profile(false),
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

fn headless_profile(resuming: bool) -> RuntimeProfile<'static> {
    RuntimeProfile::Headless {
        resuming,
        load_auto: false,
        add_dirs: false,
    }
}

#[test]
fn auto_review_uses_native_headless_plugin_and_preserves_web_selection() {
    let web = model_configuration("custom");
    let mut target = String::from_utf8(model_configuration("deepseek")).unwrap();
    target.push_str(
        "- {id: headless-startup, name: '@deepseek-ai/dsh-headless/startup'}
- {id: headless-runner, name: '@deepseek-ai/dsh-headless'}
- {id: approval, name: '@deepseek-ai/dsh-user-approval'}
- id: permission
  name: '@deepseek-ai/dsh-permission-presets'
  config:
    presets:
      read-only: {sandbox: read-only}
      workspace-write: {sandbox: workspace-write}
",
    );
    let profile = RuntimeProfile::Headless {
        resuming: false,
        load_auto: true,
        add_dirs: false,
    };
    let (patch, settings) = runtime_config(&web, target.as_bytes(), profile, None, None).unwrap();
    let patch: Vec<Value> = serde_yaml_ng::from_slice(&patch).unwrap();
    assert_eq!(settings.model.as_deref(), Some("custom/same-name"));
    assert_eq!(settings.reasoning_effort.as_deref(), Some("max"));
    assert_eq!(
        patch.last().unwrap()["insert"][0]["name"],
        AUTO_REVIEW_PLUGIN
    );
    assert!(patch.iter().all(|entry| entry["id"] != "permission"));

    for disabled in ["false", "true", "!!js someCondition()"] {
        let target = format!(
            "{target}- {{id: auto-review, name: '{AUTO_REVIEW_PLUGIN}', disabled: {disabled}}}\n"
        );
        let result = runtime_config(&web, target.as_bytes(), profile, None, None);
        if disabled == "false" {
            let patch: Vec<Value> = serde_yaml_ng::from_slice(&result.unwrap().0).unwrap();
            assert!(patch.iter().all(|entry| entry.get("insert").is_none()));
        } else {
            assert!(
                result
                    .unwrap_err()
                    .message
                    .contains("disabled or incompatible")
            );
        }
    }
    let target = target.replace(
        "{sandbox: workspace-write}",
        "{sandbox: danger-full-access}",
    );
    assert!(runtime_config(&web, target.as_bytes(), profile, None, None).is_err());
}

#[test]
fn missing_native_auto_review_is_reported_as_unavailable() {
    for message in [
        "permission: unknown preset \"auto\" (known: read-only, workspace-write, danger-full-access)",
        "permission: cannot restore preset \"auto\" without its active integration",
    ] {
        let mut output = ParsedOutput::default();
        ingest_output(&mut output, "error", &json!({"message": message}));
        assert_eq!(
            output.failure_detail.unwrap().code.as_deref(),
            Some("deepseek_auto_review_unavailable")
        );
    }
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
        &config,
        request.reasoning_effort.as_deref(),
        Some(CommandResume {
            id: "session-1",
            deepseek_restore_auto: false,
        }),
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
            headless_profile(false),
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
            headless_profile(false),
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
        headless_profile(false),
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
        headless_profile(true),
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
            headless_profile(false),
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

fn acp_execution_configuration(native_plugin: &str) -> Vec<u8> {
    let mut acp = format!(
        "{}{ACP_ENTRIES}",
        String::from_utf8(model_configuration("other")).unwrap()
    );
    acp.push_str(
        r#"- id: sandbox-policy
  name: '@deepseek-ai/dsh-sandbox-policy'
  config:
    mode: danger-full-access
    workspaceRoot: /wrong
    additionalWritableRoots: [/other]
    requireSandbox: true
- id: approval
  name: '@deepseek-ai/dsh-user-approval'
  config:
    policy: never
- id: permission
  name: '@deepseek-ai/dsh-permission-presets'
  config:
    presets:
      read-only: {sandbox: read-only, approval: ask, name: Read only}
      workspace-write: {sandbox: workspace-write, approval: ask}
      danger-full-access: {sandbox: danger-full-access, approval: never}
      auto: {sandbox: workspace-write, approval: never}
    defaultPreset: auto
"#,
    );
    for (id, plugin) in [
        ("acp-app-startup", "acp-app"),
        ("sandbox", "sandbox-local"),
        ("subprocess", "subprocess-local"),
        ("fs-sandbox", "fs-sandbox"),
        ("tool-fs", "tool-fs"),
        ("shell-env", "shell-env"),
        ("working-directory", "working-directory"),
        ("working-directory-context", "working-directory-context"),
        ("bash-sandbox", "bash-sandbox"),
        ("tool-bash", "tool-bash"),
        ("pwsh-sandbox", "pwsh-sandbox"),
        ("tool-pwsh", "tool-pwsh"),
    ] {
        acp.push_str(&format!(
            "- id: {id}\n  name: '@deepseek-ai/dsh-{plugin}'\n"
        ));
        if id.contains("bash") {
            acp.push_str("  disabled: !!js process.platform === 'win32'\n");
        } else if id.contains("pwsh") {
            acp.push_str("  disabled: !!js process.platform !== 'win32'\n");
        }
    }
    if native_plugin == "tool-executor-native" {
        acp.push_str(
            "- id: tool-working-directory\n  name: '@deepseek-ai/dsh-tool-working-directory'\n",
        );
    }
    acp.push_str(&format!(
        "- id: {native_plugin}\n  name: '@deepseek-ai/dsh-{native_plugin}'\n"
    ));
    acp.into_bytes()
}

#[test]
fn acp_execution_preserves_native_config_and_isolates_storage() {
    let web = model_configuration("web/provider");
    for native_plugin in ["tool-executor-native", "tool-registry-native"] {
        assert_acp_execution_patch(&web, native_plugin);
    }
}

fn assert_acp_execution_patch(web: &[u8], native_plugin: &str) {
    let acp = acp_execution_configuration(native_plugin);
    let generate = || {
        runtime_config(
            web,
            &acp,
            RuntimeProfile::AcpExecution,
            Some("other/override"),
            Some("low"),
        )
        .unwrap()
    };
    let (contents, desired) = generate();
    assert_eq!(contents, generate().0);
    assert_eq!(desired.model.as_deref(), Some("other/override"));
    assert_eq!(desired.reasoning_effort.as_deref(), Some("low"));
    let patch = String::from_utf8(contents).unwrap();
    assert!(
        patch.contains("!!js dshHomePath('pivor-acp-v1/sessions')"),
        "{patch}"
    );
    assert!(patch.contains("!!js dshHomePath('pivor-acp-v1/storages')"));
    assert!(patch.contains("!!js process.cwd()"));
    assert!(patch.contains("!!js process.env.CLIENT_SETTING"));
    assert!(!patch.contains("pivor-mcp"));
    let entries: Vec<Value> = serde_yaml_ng::from_str(&patch).unwrap();
    let entry = |id| entries.iter().find(|entry| entry["id"] == id).unwrap();
    let config = |id| &entry(id)["config"];
    if native_plugin == "tool-executor-native" {
        assert_eq!(entry("tool-working-directory")["disabled"], true);
    } else {
        assert!(
            !entries
                .iter()
                .any(|entry| entry["id"] == "tool-working-directory")
        );
    }
    assert!(!entries.iter().any(|entry| matches!(
        entry["id"].as_str(),
        Some(
            "working-directory"
                | "working-directory-context"
                | "tool-executor-native"
                | "tool-registry-native"
        )
    )));
    assert_eq!(config("sandbox-policy")["mode"], "read-only");
    assert_eq!(config("sandbox-policy")["requireSandbox"], true);
    assert_eq!(
        config("sandbox-policy")["additionalWritableRoots"]
            .as_sequence()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(config("session-persistence-jsonl")["compression"], "none");
    assert_eq!(config("approval")["policy"], "ask");
    let permission = config("permission");
    assert_eq!(permission["defaultPreset"], "read-only");
    let presets = permission["presets"].as_mapping().unwrap();
    assert_eq!(presets.len(), 2);
    assert_eq!(presets["read-only"]["name"], "Read only");
    assert_eq!(presets["workspace-write"]["approval"], "ask");
    assert_eq!(config("agent-default-model")["provider"], "web/provider");
    assert_eq!(config("acp")["model"], "same-name");
    assert!(config("llm-pi-ai")["providers"].get("custom").is_some());
}

#[test]
fn acp_execution_fails_closed_when_required_plugins_or_presets_change() {
    let web = model_configuration("web");
    let acp = String::from_utf8(acp_execution_configuration("tool-registry-native")).unwrap();
    let shell = if cfg!(windows) { "pwsh" } else { "bash" };
    for (changed, expected) in [
        (
            acp.replace("- id: fs-sandbox", "- id: other-fs"),
            "fs-sandbox",
        ),
        (
            acp.replace("name: '@deepseek-ai/dsh-tool-fs'", "name: wrong"),
            "tool-fs",
        ),
        (
            acp.replace(&format!("- id: {shell}-sandbox"), "- id: other-shell"),
            "sandbox",
        ),
        (
            acp.replace(
                "  name: '@deepseek-ai/dsh-user-approval'",
                "  name: '@deepseek-ai/dsh-user-approval'\n  disabled: true",
            ),
            "approval",
        ),
        (
            acp.replace(
                "workspace-write: {sandbox: workspace-write, approval: ask}",
                "workspace-write: {sandbox: workspace-write, approval: never}",
            ),
            "workspace-write",
        ),
        (
            acp.replace(
                "read-only: {sandbox: read-only, approval: ask, name: Read only}",
                "unrelated: {}",
            ),
            "read-only",
        ),
    ] {
        let error = runtime_config(
            &web,
            changed.as_bytes(),
            RuntimeProfile::AcpExecution,
            None,
            None,
        )
        .unwrap_err();
        assert_eq!(error.code, "deepseek_config_error");
        assert!(error.message.contains(expected), "{}", error.message);
    }
}

#[test]
fn acp_execution_requires_one_enabled_native_plugin_with_a_matching_id_and_name() {
    let web = model_configuration("web");
    for (native, other) in [
        ("tool-executor-native", "tool-registry-native"),
        ("tool-registry-native", "tool-executor-native"),
    ] {
        let acp = String::from_utf8(acp_execution_configuration(native)).unwrap();
        let entry = |id, name| format!("- id: {id}\n  name: '@deepseek-ai/dsh-{name}'\n");
        let original = entry(native, native);
        let base = acp.strip_suffix(&original).unwrap();
        let other_entry = entry(other, other);
        for (case, profile) in [
            ("missing", base.to_owned()),
            ("duplicate", format!("{acp}{original}")),
            ("both", format!("{acp}{other_entry}")),
            (
                "both with one disabled",
                format!("{acp}{other_entry}  disabled: true\n"),
            ),
            ("mismatched name", format!("{base}{}", entry(native, other))),
            (
                "unknown name",
                format!("{base}{}", entry(native, "unrelated")),
            ),
            (
                "unknown id",
                format!("{base}{}", entry("unrelated", native)),
            ),
            (
                "duplicate package",
                format!("{acp}{}", entry("unrelated", native)),
            ),
            ("disabled", format!("{acp}  disabled: true\n")),
            ("dynamic disabled", format!("{acp}  disabled: !!js false\n")),
        ] {
            let error = runtime_config(
                &web,
                profile.as_bytes(),
                RuntimeProfile::AcpExecution,
                None,
                None,
            )
            .unwrap_err();
            assert_eq!(error.code, "deepseek_config_error", "{native}: {case}");
            assert!(error.message.contains(native), "{native}: {case}: {error}");
        }
    }
}

use crate::adapters::interaction::{Action, Interaction};
use pivor_core::{ApprovalKind, CliId, Settings};
use serde_json::Value as Json;

fn acp_start(
    cwd: &Path,
    session: Option<&str>,
    permission: PermissionMode,
    model: Option<&str>,
    effort: Option<&str>,
) -> Interaction {
    let mut config = Settings::default()
        .clis
        .into_iter()
        .find(|cli| cli.id == CliId::Deepseek)
        .unwrap();
    config.permission = permission;
    config.interactive_approval = true;
    let task = serde_json::from_value(
        json!({"cli_id":"deepseek","cwd":cwd,"prompt":"Inspect the workspace"}),
    )
    .unwrap();
    let (interaction, init) = Interaction::start(
        &config,
        &task,
        cwd,
        session,
        ResolvedSettings::new(model, effort),
    )
    .unwrap();
    assert_eq!(init["method"], "initialize");
    assert_eq!(init["params"]["protocolVersion"], 1);
    interaction
}

fn acp_receive(
    cli: &mut Interaction,
    output: &mut ParsedOutput,
    mut frame: Json,
) -> Result<Action, ApiError> {
    frame["jsonrpc"] = json!("2.0");
    cli.receive(&frame.to_string(), output)
}

fn acp_config(provider: &str, effort: &str) -> Json {
    json!({"configOptions":[
        {"type":"select","id":"model","currentValue":json!([provider,"same"]).to_string(),"options":[
            {"group":"first","options":[{"value":"[\"first\", \"same\"]"}]},
            {"group":"second","options":[{"value":"[\"second\", \"same\"]"}]}
        ]},
        {"type":"select","id":"reasoning_effort","currentValue":effort,"options":[
            {"value":""},{"value":"low"},{"value":"high"}
        ]}
    ]})
}

fn acp_open(cli: &mut Interaction, output: &mut ParsedOutput, resuming: bool) -> Json {
    let Action::Send(open) = acp_receive(
        cli,
        output,
        json!({"id":1,"result":{
            "protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"close":{},"resume":{}}}
        }}),
    )
    .unwrap() else {
        panic!("expected a session request")
    };
    assert_eq!(
        open["method"],
        if resuming {
            "session/resume"
        } else {
            "session/new"
        }
    );
    assert_eq!(open["params"]["mcpServers"], json!([]));
    let mut result = acp_config("first", "low");
    if resuming {
        assert_eq!(open["params"]["sessionId"], "session");
    } else {
        result["sessionId"] = json!("session");
    }
    result
}

fn acp_prompting(cwd: &Path, permission: PermissionMode) -> (Interaction, ParsedOutput) {
    let mut cli = acp_start(
        cwd,
        Some("session"),
        permission,
        Some("first/same"),
        Some("low"),
    );
    let mut output = ParsedOutput::default();
    let opened = acp_open(&mut cli, &mut output, true);
    assert!(matches!(
        acp_receive(&mut cli, &mut output, json!({"id":2,"result":opened})).unwrap(),
        Action::Started(Some(frame)) if frame["method"] == "session/prompt" && frame["id"] == 3
    ));
    assert_eq!(output.session_id.as_deref(), Some("session"));
    (cli, output)
}

fn acp_update(update: Json) -> Json {
    json!({"method":"session/update","params":{"sessionId":"session","update":update}})
}

#[test]
fn acp_selects_model_then_effort_and_requires_close_acknowledgement() {
    let dir = tempfile::tempdir().unwrap();
    let mut cli = acp_start(
        dir.path(),
        None,
        PermissionMode::ReadOnly,
        Some("second/same"),
        Some("high"),
    );
    let mut output = ParsedOutput::default();
    let opened = acp_open(&mut cli, &mut output, false);
    assert!(matches!(
        acp_receive(&mut cli, &mut output, json!({"id":2,"result":opened})).unwrap(),
        Action::Send(frame) if frame["params"]["configId"] == "model"
            && frame["params"]["value"] == "[\"second\", \"same\"]"
    ));
    assert!(matches!(
        acp_receive(&mut cli, &mut output, json!({"id":3,"result":acp_config("second", "")})).unwrap(),
        Action::Send(frame) if frame["params"]["configId"] == "reasoning_effort"
            && frame["params"]["value"] == "high"
    ));
    assert!(matches!(
        acp_receive(&mut cli, &mut output, json!({"id":4,"result":acp_config("second", "high")})).unwrap(),
        Action::Started(Some(frame)) if frame["method"] == "session/prompt"
    ));
    for (kind, content) in [
        ("agent_thought_chunk", "private thought"),
        ("usage_update", "ignore"),
        ("agent_message_chunk", "answer"),
    ] {
        acp_receive(
            &mut cli,
            &mut output,
            acp_update(json!({"sessionUpdate":kind,"content":{"type":"text","text":content}})),
        )
        .unwrap();
    }
    assert_eq!(output.answer, "answer");
    let Action::Closing(close) = acp_receive(
        &mut cli,
        &mut output,
        json!({"id":5,"result":{"stopReason":"end_turn"}}),
    )
    .unwrap() else {
        panic!("expected session/close")
    };
    assert_eq!(close["method"], "session/close");
    assert!(!output.completed);
    acp_receive(&mut cli, &mut output, json!({"id":6,"result":{}})).unwrap();
    assert!(output.completed);
    assert!(output.failure.is_none());
}

#[test]
fn acp_rejects_a_mismatched_selection_and_invalid_config_update() {
    let dir = tempfile::tempdir().unwrap();
    let mut cli = acp_start(
        dir.path(),
        None,
        PermissionMode::ReadOnly,
        Some("second/same"),
        Some("high"),
    );
    let mut output = ParsedOutput::default();
    let opened = acp_open(&mut cli, &mut output, false);
    acp_receive(&mut cli, &mut output, json!({"id":2,"result":opened})).unwrap();
    assert_eq!(
        acp_receive(
            &mut cli,
            &mut output,
            json!({"id":3,"result":acp_config("first", "low")})
        )
        .err()
        .unwrap()
        .code,
        "approval_protocol"
    );
    let (mut cli, mut output) = acp_prompting(dir.path(), PermissionMode::ReadOnly);
    let mut update = acp_config("first", "low");
    update["sessionUpdate"] = json!("config_option_update");
    acp_receive(&mut cli, &mut output, acp_update(update.clone())).unwrap();
    update["configOptions"][1]["currentValue"] = json!("unknown");
    assert!(acp_receive(&mut cli, &mut output, acp_update(update)).is_err());
}

fn permission_request(tool: &str, id: u64) -> Json {
    json!({"id":id,"method":"session/request_permission","params":{"sessionId":"session",
    "toolCall":{"toolCallId":tool},"options":[
        {"kind":"allow_once","optionId":"opaque-allow"},
        {"kind":"reject_once","optionId":"opaque-deny"}
    ]}})
}

fn tool_update(id: &str, title: &str, mut raw: Json) -> Json {
    if raw.is_object() && raw.get("sandbox_permissions").is_none() {
        raw["sandbox_permissions"] = json!("workspace-write");
        raw["justification"] = json!("Needed for this action");
    }
    acp_update(
        json!({"sessionUpdate":"tool_call","kind":"other","status":"in_progress","toolCallId":id,"title":title,"rawInput":raw}),
    )
}

#[test]
fn acp_links_permission_to_native_input_and_clears_finished_tools() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    let path = cwd.join("src/new.txt");
    let (mut cli, mut output) = acp_prompting(&cwd, PermissionMode::AllowEdits);
    for (index, (title, raw, kind, path_key, expected_path)) in [
        (
            "write",
            json!({"file_path":cwd.join("src/./new.txt"),"content":"private payload"}),
            ApprovalKind::FileChange,
            "file_path",
            path.clone(),
        ),
        (
            "edit",
            json!({"file_path":path,"old_string":"before","new_string":"","replace_all":true}),
            ApprovalKind::FileChange,
            "file_path",
            path,
        ),
        (
            "bash",
            json!({"command":"cargo check","description":"Check the project","workdir":cwd.join("src/.")}),
            ApprovalKind::Command,
            "workdir",
            cwd.join("src"),
        ),
        (
            "pwsh",
            json!({"command":"Get-ChildItem","description":"List workspace files","workdir":cwd}),
            ApprovalKind::Command,
            "workdir",
            cwd.clone(),
        ),
    ].into_iter().enumerate() {
        acp_receive(&mut cli, &mut output, tool_update(title, title, raw)).unwrap();
        assert!(output.steps.iter().all(|step| step.detail.is_none()));
        let Action::Request(review) =
            acp_receive(&mut cli, &mut output, permission_request(title, 10 + index as u64)).unwrap()
        else {
            panic!("expected review for {title}")
        };
        assert_eq!(json!(review.kind), json!(kind));
        let (_, arguments) = review.detail.split_once('\n').unwrap();
        let arguments: Json = serde_json::from_str(arguments).unwrap();
        assert_eq!(arguments[path_key], json!(expected_path));
        assert!(review.detail.len() <= 16 * 1024);
        assert_eq!(
            review.allow["result"]["outcome"]["optionId"],
            "opaque-allow"
        );
        assert_eq!(review.deny["result"]["outcome"]["optionId"], "opaque-deny");
        assert!(cli.still_local(title));
        assert!(matches!(
            acp_receive(&mut cli, &mut output, acp_update(json!({"sessionUpdate":"tool_call_update","toolCallId":title,"status":"completed"}))).unwrap(),
            Action::Finished(item) if item == title
        ));
        assert!(!cli.still_local(title));
        assert!(matches!(
            acp_receive(&mut cli, &mut output, permission_request(title, 20 + index as u64)).unwrap(),
            Action::Send(_)
        ));
    }
    let unsupported = json!({"id":9,"method":"client/unrecognized","params":{}});
    assert!(
        matches!(acp_receive(&mut cli, &mut output, unsupported).unwrap(), Action::Send(frame) if frame["error"]["code"] == -32601)
    );
}

#[test]
fn acp_bash_allows_missing_description_without_relaxing_other_arguments() {
    let directory = tempfile::tempdir().unwrap();
    let cwd = directory.path().canonicalize().unwrap();
    let (mut cli, mut output) = acp_prompting(&cwd, PermissionMode::AllowEdits);
    let input = json!({
        "command": "pwd", "workdir": cwd, "run_in_background": false, "timeoutMs": 1000,
        "sandbox_permissions": "workspace-write", "justification": "Check the workspace"
    });
    acp_receive(
        &mut cli,
        &mut output,
        tool_update("bash", "bash", input.clone()),
    )
    .unwrap();
    let Action::Request(approval) =
        acp_receive(&mut cli, &mut output, permission_request("bash", 10)).unwrap()
    else {
        panic!("expected review for bash without a description")
    };
    assert_eq!(json!(approval.kind), json!(ApprovalKind::Command));
    let (_, arguments) = approval.detail.split_once('\n').unwrap();
    assert_eq!(serde_json::from_str::<Json>(arguments).unwrap(), input);

    for (index, (tool, change)) in [
        ("pwsh", json!({})),
        ("bash", json!({"description": null})),
        ("bash", json!({"description": 1})),
        ("bash", json!({"description": ""})),
        ("bash", json!({"description": "  "})),
        ("bash", json!({"command": null})),
        ("bash", json!({"command": "  "})),
        ("bash", json!({"workdir": null})),
        ("bash", json!({"workdir": "relative"})),
        ("bash", json!({"workdir": cwd.join("../outside")})),
        ("bash", json!({"justification": null})),
        ("bash", json!({"justification": "  "})),
        ("bash", json!({"sandbox_permissions": "danger-full-access"})),
        ("bash", json!({"sandbox_permissions": "read-only"})),
        ("bash", json!({"run_in_background": true})),
        ("bash", json!({"timeoutMs": 0})),
        ("bash", json!({"extra": true})),
    ]
    .into_iter()
    .enumerate()
    {
        let mut changed = input.clone();
        changed
            .as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        let id = format!("shell-{index}");
        acp_receive(&mut cli, &mut output, tool_update(&id, tool, changed)).unwrap();
        assert!(
            matches!(
                acp_receive(&mut cli, &mut output, permission_request(&id, 11 + index as u64)).unwrap(),
                Action::Send(frame) if frame["result"]["outcome"]["optionId"] == "opaque-deny"
            ),
            "{tool}: {change}"
        );
    }
}

#[test]
fn acp_rejects_unsafe_or_ambiguous_approvals() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    let inside = cwd.join("inside");
    let (mut cli, mut output) = acp_prompting(&cwd, PermissionMode::AllowEdits);
    for (index, (title, raw)) in [
        ("apply_patch", json!({"file_path":"inside"})),
        ("unknown", json!({"file_path":"inside"})),
        ("write", json!("not an object")),
        ("write", json!({"file_path":"inside"})),
        ("write", json!({"file_path":"inside","content":""})),
        ("edit", json!({"file_path":"inside","old_string":"old","new_string":"new"})),
        ("write", json!({"file_path":cwd.join("../outside"),"content":""})),
        ("write", json!({"file_path":inside,"content":"","sandbox_permissions":"danger-full-access","justification":"Test"})),
        ("write", json!({"file_path":inside,"content":"界".repeat(6000)})),
        ("bash", json!({"command":"pwd","description":"Show directory"})),
        ("pwsh", json!({"command":"Get-Location","description":"Show directory","workdir":"src"})),
        ("bash", json!({"command":"pwd","description":"Show directory","workdir":"/outside"})),
        ("bash", json!({"command":"pwd","description":"Show directory","workdir":cwd,"run_in_background":true})),
    ].into_iter().enumerate() {
        let id = format!("tool-{index}");
        acp_receive(&mut cli, &mut output, tool_update(&id, title, raw)).unwrap();
        assert!(matches!(
            acp_receive(&mut cli, &mut output, permission_request(&id, index as u64)).unwrap(),
            Action::Send(frame) if frame["result"]["outcome"]["optionId"] == "opaque-deny"
        ), "{title} {index}");
    }
    for (rpc_id, id, field, value) in [
        (30, "wrong", "sessionId", json!("other-session")),
        (
            31,
            "duplicate",
            "options",
            json!([{"kind":"allow_once","optionId":"1"},{"kind":"allow_once","optionId":"2"},{"kind":"reject_once","optionId":"3"}]),
        ),
        (
            32,
            "no-deny",
            "options",
            json!([{"kind":"allow_once","optionId":"1"}]),
        ),
    ] {
        acp_receive(
            &mut cli,
            &mut output,
            tool_update(id, "write", json!({"file_path":inside,"content":""})),
        )
        .unwrap();
        let mut request = permission_request(id, rpc_id);
        request["params"][field] = value;
        assert!(matches!(
            acp_receive(&mut cli, &mut output, request).unwrap(),
            Action::Send(_)
        ));
    }
    let (mut cli, mut output) = acp_prompting(dir.path(), PermissionMode::ReadOnly);
    acp_receive(
        &mut cli,
        &mut output,
        tool_update("write", "write", json!({"file_path":inside,"content":""})),
    )
    .unwrap();
    assert!(
        matches!(acp_receive(&mut cli, &mut output, permission_request("write", 9)).unwrap(), Action::Send(frame) if frame["result"]["outcome"]["optionId"] == "opaque-deny")
    );
}

#[cfg(unix)]
#[test]
fn acp_blocks_symlink_escapes_and_rechecks_paths_after_review() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("workspace");
    let outside = root.path().join("outside");
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, cwd.join("escape")).unwrap();
    let (mut cli, mut output) = acp_prompting(&cwd, PermissionMode::AllowEdits);
    acp_receive(
        &mut cli,
        &mut output,
        tool_update(
            "blocked",
            "write",
            json!({"file_path":cwd.join("escape/no.txt"),"content":""}),
        ),
    )
    .unwrap();
    assert!(matches!(
        acp_receive(&mut cli, &mut output, permission_request("blocked", 10)).unwrap(),
        Action::Send(_)
    ));
    acp_receive(
        &mut cli,
        &mut output,
        tool_update(
            "pending",
            "write",
            json!({"file_path":cwd.join("new/no.txt"),"content":""}),
        ),
    )
    .unwrap();
    assert!(matches!(
        acp_receive(&mut cli, &mut output, permission_request("pending", 11)).unwrap(),
        Action::Request(_)
    ));
    std::os::unix::fs::symlink(&outside, cwd.join("new")).unwrap();
    assert!(!cli.still_local("pending"));
}

#[test]
fn acp_rejects_tampered_terminal_updates_for_active_tools() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    for status in ["completed", "failed"] {
        for (field, value) in [
            ("rawInput", Json::Null),
            ("title", json!("edit")),
            ("kind", json!("execute")),
        ] {
            let (mut cli, mut output) = acp_prompting(&cwd, PermissionMode::AllowEdits);
            acp_receive(
                &mut cli,
                &mut output,
                tool_update(
                    "write",
                    "write",
                    json!({"file_path":cwd.join("file"),"content":""}),
                ),
            )
            .unwrap();
            let mut update = json!({
                "sessionUpdate":"tool_call_update","toolCallId":"write","status":status,
                "title":"write","kind":"other"
            });
            update[field] = value;
            assert_eq!(
                acp_receive(&mut cli, &mut output, acp_update(update))
                    .err()
                    .unwrap()
                    .code,
                "approval_protocol"
            );
            assert!(cli.still_local("write"));
        }
    }
}

#[test]
fn acp_cancellation_answers_all_pending_requests_before_closing() {
    let dir = tempfile::tempdir().unwrap();
    let (mut cli, mut output) = acp_prompting(dir.path(), PermissionMode::AllowEdits);
    let frames = cli.cancel([json!(7), json!("eight")].iter()).unwrap();
    assert_eq!(
        frames[0],
        json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"session"}})
    );
    for (offset, id) in [json!(7), json!("eight")].into_iter().enumerate() {
        assert_eq!(frames[offset + 1]["id"], id);
        assert_eq!(
            frames[offset + 1]["result"]["outcome"],
            json!({"outcome":"cancelled"})
        );
    }
    assert!(matches!(
        acp_receive(&mut cli, &mut output, json!({"id":3,"result":{"stopReason":"cancelled"}})).unwrap(),
        Action::Closing(frame) if frame["method"] == "session/close"
    ));
    assert!(!output.completed);
    acp_receive(&mut cli, &mut output, json!({"id":4,"result":{}})).unwrap();
    assert!(output.completed && output.cancelled);
}

#[test]
fn acp_preserves_native_stop_reasons_and_rpc_error_codes() {
    let dir = tempfile::tempdir().unwrap();
    for reason in ["max_tokens", "max_turn_requests", "refusal", "-32603"] {
        let (mut cli, mut output) = acp_prompting(dir.path(), PermissionMode::ReadOnly);
        let frame = if reason == "-32603" {
            json!({"id":3,"error":{
                "code":-32603,"message":"private-rpc-message",
                "detail":"private-rpc-detail","data":{"detail":"private-nested-detail"}
            }})
        } else {
            json!({"id":3,"result":{"stopReason":reason}})
        };
        assert!(matches!(
            acp_receive(&mut cli, &mut output, frame).unwrap(),
            Action::Closing(_)
        ));
        acp_receive(&mut cli, &mut output, json!({"id":4,"result":{}})).unwrap();
        if reason == "-32603" {
            assert_eq!(
                output.failure.as_deref(),
                Some("Harness ACP reported an internal error")
            );
            assert_eq!(
                output.failure_detail.as_ref().unwrap().category,
                pivor_core::TaskFailureCategory::Protocol
            );
        }
        assert_eq!(output.failure_detail.unwrap().code.as_deref(), Some(reason));
        assert!(output.completed && !output.cancelled);
    }
}

#[test]
fn acp_failed_handoff_redacts_legacy_rpc_diagnostics_and_controls_tool_titles() {
    let directory = tempfile::tempdir().unwrap();
    let (mut cli, mut output) = acp_prompting(directory.path(), PermissionMode::AllowEdits);
    acp_receive(
        &mut cli,
        &mut output,
        tool_update(
            "unknown",
            "private-tool-argument",
            json!({"command":"private-command"}),
        ),
    )
    .unwrap();
    assert_eq!(output.steps[0].title, "Tool");
    let task: TaskRecord = serde_json::from_value(json!({
        "id":"task","cli_id":"deepseek","cwd":"/workspace","prompt":"run",
        "state":"failed","created_at":"","updated_at":"",
        "interactive_approval":true,"output":"","output_truncated":false,
        "error":"private-rpc-message",
        "failure":{"source":"cli","category":"network","message":"private-rpc-detail","code":"-32603"},
        "events":[{"sequence":1,"kind":"interactive","text":"private-approval-body","steps":output.steps}]
    }))
    .unwrap();
    let evidence = handoff_evidence(&task, &EvidencePolicy::default());
    assert_eq!(evidence.actions[0].label, "Tool");
    assert_eq!(
        evidence.diagnostics[0].message,
        "Harness ACP reported an internal error"
    );
    assert!(!format!("{evidence:?}").contains("private-"));
}

#[test]
fn acp_handoff_carries_tool_steps_without_raw_approval_text() {
    let task: TaskRecord = serde_json::from_value(json!({
        "id":"task","cli_id":"deepseek","cwd":"/workspace","prompt":"run",
        "state":"succeeded","created_at":"","updated_at":"",
        "interactive_approval":true,"output":"answer","output_truncated":false,
        "events":[{"sequence":1,"kind":"interactive","text":"private approval body","steps":[
            {"id":"tool","title":"write","kind":"file_change","state":"completed"}
        ]}]
    }))
    .unwrap();
    let evidence = handoff_evidence(&task, &EvidencePolicy::default());
    assert!(evidence.completeness.tool_trace_available);
    assert_eq!(evidence.actions.len(), 1);
    assert_eq!(evidence.actions[0].label, "write");
    assert!(evidence.actions[0].detail.is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn acp_manager_waits_for_tool_results_and_closes_on_cancellation() {
    use crate::{manager::TaskManager, service_log::ServiceLog, storage::Store};
    use pivor_core::{ApprovalDecision, ApprovalResponse, ResumeTaskRequest, ServiceOrigin};
    use std::{fs, os::unix::fs::PermissionsExt, sync::Arc};

    let directory = tempfile::tempdir().unwrap();
    let cwd = directory.path().canonicalize().unwrap();
    fs::create_dir(cwd.join("logs")).unwrap();
    fs::write(cwd.join("web.yml"), model_configuration("web")).unwrap();
    fs::write(
        cwd.join("acp.yml"),
        acp_execution_configuration("tool-executor-native"),
    )
    .unwrap();
    let executable = cwd.join("dsh-fixture");
    fs::write(&executable, r#"#!/bin/sh
set -eu
if [ "$1" = --version ]; then
    printf '%s\n' 'dsh 0.2.2-rc.5'
    exit 0
fi
if [ "$3" = --dump-config ]; then
    exec /bin/cat "$2.yml"
fi
[ "$1 $2 $3" = '--profile acp --patch' ] && [ -f "$4" ] || exit 2
read_frame() {
    IFS= read -r frame
    case "$frame" in *"$1"*) ;; *) exit 3 ;; esac
}
read_frame '"method":"initialize"'
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"resume":{},"close":{}}}}}'
read_frame '"method":"session/new"'
id="$PIVOR_PARENT_TASK_ID"
printf '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"%s","configOptions":[{"id":"model","type":"select","currentValue":"[\\"web\\",\\"same-name\\"]","options":[{"group":"web","options":[{"value":"[\\"web\\",\\"same-name\\"]"}]}]},{"id":"reasoning_effort","type":"select","currentValue":"max","options":[{"value":"max"}]}]}}\n' "$id"
read_frame '"method":"session/prompt"'
case "$frame" in *cancel*) mode=cancel ;; *missing*) mode=missing ;; *) mode=allow ;; esac
printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"tool_call","title":"write","kind":"other","status":"in_progress","toolCallId":"write-1","rawInput":{"file_path":"%s/result.txt","content":"private marker","sandbox_permissions":"workspace-write","justification":"Test the approval channel"}}}}\n' "$id" "$PWD"
printf '{"jsonrpc":"2.0","id":81,"method":"session/request_permission","params":{"sessionId":"%s","toolCall":{"toolCallId":"write-1"},"options":[{"kind":"allow_once","optionId":"opaque-allow"},{"kind":"reject_once","optionId":"opaque-deny"}]}}\n' "$id"
if [ "$mode" = cancel ]; then
    read_frame '"method":"session/cancel"'
    read_frame '"outcome":"cancelled"'
    printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"cancelled"}}'
else
    read_frame '"optionId":"opaque-allow"'
    if [ "$mode" = allow ]; then
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"tool_call_update","toolCallId":"write-1","status":"completed"}}}\n' "$id"
    fi
    printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'
fi
read_frame '"method":"session/close"'
printf '%s\n' '{"jsonrpc":"2.0","id":4,"result":{}}'
if IFS= read -r frame; then exit 4; fi
[ -f "$4" ]
printf '%s\n' "$mode" > "$mode.closed"
"#).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();

    let store = Store::open(&cwd.join("pivor.sqlite3")).await.unwrap();
    let mut settings = Settings::default();
    let cli = settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Deepseek)
        .unwrap();
    cli.enabled = true;
    cli.executable = executable.to_str().unwrap().into();
    cli.permission = PermissionMode::AllowEdits;
    cli.interactive_approval = true;
    store.save_settings(settings).await.unwrap();
    let manager = TaskManager::new(
        store,
        cwd.clone(),
        Arc::new(ServiceLog::new(cwd.clone())),
        ServiceOrigin::Cli,
    );

    let mut finished = None;
    for (prompt, state) in [
        ("allow", TaskState::Succeeded),
        ("cancel", TaskState::Cancelled),
        ("missing", TaskState::Interrupted),
    ] {
        let request = serde_json::from_value(json!({
            "cli_id":"deepseek","cwd":cwd,"prompt":prompt,"worktree":false,"timeout_secs":10
        }))
        .unwrap();
        let task = manager.start(request).await.unwrap();
        let waiting = manager.wait(&task.id, 5, None).await.unwrap();
        let approval = waiting.pending_approval().unwrap_or_else(|| {
            panic!(
                "expected approval, got {:?}: {:?}",
                waiting.state, waiting.error
            )
        });
        assert!(approval.detail.as_ref().unwrap().contains("private marker"));
        if prompt == "cancel" {
            manager.cancel(&task.id, None).await.unwrap();
        } else {
            manager
                .answer_approval(
                    &task.id,
                    ApprovalResponse {
                        request_id: approval.request_id.clone(),
                        decision: ApprovalDecision::ApproveOnce,
                    },
                )
                .await
                .unwrap();
        }
        let result = manager.wait(&task.id, 5, None).await.unwrap();
        assert_eq!(result.state, state, "{:?}", result.error);
        assert!(
            result
                .approvals
                .iter()
                .all(|approval| approval.detail.is_none())
        );
        if prompt == "missing" {
            assert_eq!(
                result.failure.as_ref().unwrap().code.as_deref(),
                Some(UNCONFIRMED_STOP_CODE)
            );
            assert!(
                result
                    .error
                    .as_deref()
                    .unwrap()
                    .contains("operation result")
            );
        } else {
            assert_eq!(result.exit_code, Some(0));
            assert!(cwd.join(format!("{prompt}.closed")).is_file());
        }
        assert!(fs::read_dir(&cwd).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".pivor-deepseek-")
        }));
        if prompt == "allow" {
            assert!(result.events.iter().all(|event| {
                !serde_json::to_string(event)
                    .unwrap()
                    .contains("private marker")
            }));
            finished = Some(task.id);
        }
    }
    let mut settings = manager.settings().await.unwrap();
    settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Deepseek)
        .unwrap()
        .interactive_approval = false;
    manager.save_settings(settings).await.unwrap();
    let resume: ResumeTaskRequest =
        serde_json::from_value(json!({"task_id":finished.unwrap(),"prompt":"resume"})).unwrap();
    let mismatch = manager.resume(resume).await.unwrap_err();
    assert_eq!(mismatch.code, "deepseek_channel_mismatch");
    assert!(mismatch.message.starts_with("Enable interactive approval"));
    manager.shutdown().await;
}
