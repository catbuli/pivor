use super::*;
use std::path::Path;
use toml_edit::DocumentMut;

fn setup() -> (tempfile::TempDir, Connections, Settings) {
    let dir = tempfile::tempdir().unwrap();
    let mut environment = ExecutableEnvironment::from_paths(Vec::new());
    environment.isolated_home = Some(dir.path().to_path_buf());
    let connections =
        Connections::new(dir.path().join("data with spaces"), Arc::new(environment)).unwrap();
    let mut settings = Settings::default();
    for cli in &mut settings.clis {
        cli.executable = connections.executable.to_string_lossy().into_owned();
    }
    (dir, connections, settings)
}

fn put(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn request(connections: &Connections, settings: &Settings, id: CliId) -> InstallMcpRequest {
    let status = connections
        .scan(settings)
        .into_iter()
        .find(|item| item.id == id)
        .unwrap();
    InstallMcpRequest {
        target_cli_id: id,
        expected_revision: status.revision,
        replace: false,
        confirm_target: false,
    }
}

#[cfg(unix)]
#[test]
fn unwritable_skill_directory_does_not_leave_an_installed_main_config() {
    use std::os::unix::fs::PermissionsExt;

    let (_dir, connections, settings) = setup();
    let skill = connections.home.join(".codex/skills/pivor");
    std::fs::create_dir_all(&skill).unwrap();
    let install = request(&connections, &settings, CliId::Codex);
    std::fs::set_permissions(&skill, std::fs::Permissions::from_mode(0o500)).unwrap();
    let result = connections.install(&settings, install);
    std::fs::set_permissions(&skill, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(result.is_err());
    assert!(!connections.path(CliId::Codex).exists());
    assert!(!skill.join("SKILL.md").exists());
}

fn check_item<'a>(status: &'a McpClientStatus, id: &str) -> &'a McpCheckItem {
    status.items.iter().find(|item| item.id == id).unwrap()
}

#[test]
fn changing_service_executable_preserves_mcp_files_until_explicit_replacement() {
    let (_dir, mut connections, settings) = setup();
    let original = connections.executable.clone();
    let other = connections.home.join("other path").join("pivor");
    for config in &settings.clis {
        let id = config.id;
        connections.executable = original.clone();
        let installed = connections
            .install(&settings, request(&connections, &settings, id))
            .unwrap();
        let path = connections.path(id);
        let before = std::fs::read(&path).unwrap();
        connections.executable = other.clone();
        let status = connections.inspect(config);
        assert_eq!(status.state, "different_command", "{id:?}");
        assert_eq!(status.other_mcp_command.as_deref(), original.to_str());
        assert_eq!(status.mcp_command.as_deref(), other.to_str());
        assert_ne!(installed.client.revision, status.revision);
        assert_eq!(
            check_item(&status, "mcp_config").state,
            McpCheckItemState::Outdated
        );
        assert!(status.config_key.is_none());
        let mut update = request(&connections, &settings, id);
        assert_eq!(
            connections
                .install(&settings, update.clone())
                .unwrap_err()
                .code,
            "mcp_conflict"
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let old_data = connections.data_dir.clone();
        connections.data_dir = connections.home.join("unrelated");
        assert_eq!(connections.inspect(config).state, "conflict");
        connections.data_dir = old_data;
        update.replace = true;
        let result = connections.install(&settings, update).unwrap();
        assert_eq!(result.client.state, "installed");
        assert!(result.changed);
        assert_eq!(std::fs::read(result.backup_path.unwrap()).unwrap(), before);
    }
}

#[test]
fn reports_mcp_check_states_for_every_platform() {
    let (_dir, connections, settings) = setup();
    for config in &settings.clis {
        let id = config.id;
        let path = connections.path(id);
        let missing = connections.inspect(config);
        assert_eq!(
            check_item(&missing, "mcp_config").state,
            McpCheckItemState::Missing
        );
        assert_eq!(
            check_item(&missing, "mcp_config").path.as_deref(),
            path.to_str()
        );
        let installed = connections
            .install(&settings, request(&connections, &settings, id))
            .unwrap();
        assert!(
            installed
                .client
                .items
                .iter()
                .all(|item| item.state == McpCheckItemState::Ready)
        );
        let conflicting = adapters::merge_mcp_config(
            id,
            &[],
            &json!({"command": "custom", "args": ["mcp"]}),
            false,
        )
        .unwrap()
        .0;
        std::fs::write(&path, conflicting).unwrap();
        let conflict = connections.inspect(config);
        assert_eq!(conflict.state, "conflict");
        assert_eq!(
            check_item(&conflict, "mcp_config").state,
            McpCheckItemState::Conflict
        );
        put(&path, "[");
        let invalid = connections.inspect(config);
        assert_eq!(invalid.state, "invalid");
        assert_eq!(
            check_item(&invalid, "mcp_config").state,
            McpCheckItemState::Invalid
        );
        assert!(invalid.items.iter().all(|item| !item.detail.is_empty()));
    }
}

#[test]
fn keeps_checklist_serialization_compatible_with_existing_statuses() {
    let (_dir, connections, settings) = setup();
    let status = connections.inspect(&settings.clis[0]);
    let mut serialized = serde_json::to_value(status).unwrap();
    assert_eq!(serialized["items"][0]["state"], "missing");
    serialized.as_object_mut().unwrap().remove("items");
    let previous: McpClientStatus = serde_json::from_value(serialized).unwrap();
    assert!(previous.items.is_empty());
    for (state, expected) in [
        (McpCheckItemState::Ready, "ready"),
        (McpCheckItemState::Outdated, "outdated"),
        (McpCheckItemState::Conflict, "conflict"),
        (McpCheckItemState::Missing, "missing"),
        (McpCheckItemState::Invalid, "invalid"),
    ] {
        assert_eq!(serde_json::to_value(state).unwrap(), expected);
    }
}

#[test]
fn claude_code_installation_preserves_settings_and_leaves_chat_configuration_untouched() {
    let (_dir, connections, settings) = setup();
    let id = CliId::Claude;
    let config = settings.clis.iter().find(|cli| cli.id == id).unwrap();
    let code_path = connections.home.join(".claude.json");
    let chat_path = connections
        .home
        .join("Library/Application Support/Claude/claude_desktop_config.json");
    let chat = r#"{"mcpServers":{"pivor":{"command":"chat-only"}}}"#;
    put(&chat_path, chat);
    let original = r#"{"theme":"dark","projects":{"/repo":{"hasTrustDialogAccepted":true}},"mcpServers":{"other":{"command":"keep"}}}"#;
    put(&code_path, original);
    let installed = connections
        .install(&settings, request(&connections, &settings, id))
        .unwrap();
    assert!(installed.changed);
    assert!(installed.client.tracks_client);
    assert_eq!(installed.client.state, "installed");
    assert_eq!(
        std::fs::read_to_string(installed.backup_path.unwrap()).unwrap(),
        original
    );
    let code_bytes = std::fs::read(&code_path).unwrap();
    let code: Value = serde_json::from_slice(&code_bytes).unwrap();
    assert_eq!(code["theme"], "dark");
    assert_eq!(code["projects"]["/repo"]["hasTrustDialogAccepted"], true);
    assert_eq!(code["mcpServers"]["other"]["command"], "keep");
    assert_eq!(code["mcpServers"]["pivor"]["type"], "stdio");
    let skill = connections.home.join(".claude/skills/pivor/SKILL.md");
    assert!(
        std::fs::read_to_string(&skill)
            .unwrap()
            .contains("mcp__pivor__")
    );
    let repeated = connections
        .install(&settings, request(&connections, &settings, id))
        .unwrap();
    assert!(!repeated.changed);
    assert!(repeated.backup_path.is_none());
    let stale_request = request(&connections, &settings, id);
    put(&skill, "outdated skill");
    assert_eq!(
        connections
            .install(&settings, stale_request)
            .unwrap_err()
            .code,
        "config_changed"
    );
    assert_eq!(
        check_item(&connections.inspect(config), "plugin_skill").state,
        McpCheckItemState::Outdated
    );
    let updated = connections
        .install(&settings, request(&connections, &settings, id))
        .unwrap();
    assert!(updated.changed);
    assert_eq!(
        std::fs::read_to_string(updated.backup_path.unwrap()).unwrap(),
        "outdated skill"
    );
    assert_eq!(std::fs::read(&code_path).unwrap(), code_bytes);
    assert_eq!(std::fs::read_to_string(&chat_path).unwrap(), chat);
    put(
        &code_path,
        r#"{"mcpServers":{"pivor":{"command":"custom","type":"stdio"}}}"#,
    );
    let conflict = request(&connections, &settings, id);
    assert_eq!(
        connections
            .install(&settings, conflict.clone())
            .unwrap_err()
            .code,
        "mcp_conflict"
    );
    let replaced = connections
        .install(
            &settings,
            InstallMcpRequest {
                replace: true,
                ..conflict
            },
        )
        .unwrap();
    assert!(replaced.client.tracks_client);
    assert_eq!(std::fs::read_to_string(chat_path).unwrap(), chat);
}

#[test]
fn reports_shared_zcode_pivor_as_pending_native_installation() {
    let (_dir, connections, settings) = setup();
    let id = CliId::Zcode;
    let config = settings.clis.iter().find(|cli| cli.id == id).unwrap();
    let shared = connections.home.join(".agents/mcp.json");
    let original = json!({
        "mcpServers": {
            "pivor": connections.server(id),
            "other": {"command": "keep"},
        },
    })
    .to_string();
    put(&shared, &original);
    let status = connections.inspect(config);
    assert_eq!(status.state, "installed");
    assert!(!status.tracks_client);
    let item = check_item(&status, "mcp_config");
    assert_eq!(item.state, McpCheckItemState::Outdated);
    assert!(
        item.detail
            .contains("install it in the native configuration")
    );
    assert!(!connections.path(id).exists());
    let installed = connections
        .install(&settings, request(&connections, &settings, id))
        .unwrap();
    assert!(installed.changed);
    assert!(installed.client.tracks_client);
    assert_eq!(
        check_item(&installed.client, "mcp_config").state,
        McpCheckItemState::Ready
    );
    assert_eq!(std::fs::read_to_string(shared).unwrap(), original);
    let native: Value =
        serde_json::from_slice(&std::fs::read(connections.path(id)).unwrap()).unwrap();
    assert_eq!(native["mcp"]["servers"]["other"]["command"], "keep");
}

#[test]
fn reports_each_antigravity_asset_independently() {
    let (_dir, connections, settings) = setup();
    let config = settings
        .clis
        .iter()
        .find(|config| config.id == CliId::Antigravity)
        .unwrap();
    let missing = connections.inspect(config);
    assert_eq!(missing.items.len(), 4);
    for id in ["plugin_manifest", "plugin_skill"] {
        assert_eq!(check_item(&missing, id).state, McpCheckItemState::Missing);
    }
    for file in &connections.targets[&CliId::Antigravity].plugins {
        connections
            .install(
                &settings,
                request(&connections, &settings, CliId::Antigravity),
            )
            .unwrap();
        let path = file.path.clone();
        put(&path, "");
        let outdated = connections.inspect(config);
        assert_eq!(outdated.state, "installed");
        assert!(!outdated.tracks_client);
        assert_eq!(
            check_item(&outdated, file.id).state,
            McpCheckItemState::Outdated
        );
        assert_eq!(
            check_item(&outdated, file.id).path.as_deref(),
            path.to_str()
        );
        assert!(
            outdated
                .items
                .iter()
                .filter(|item| item.id != file.id)
                .all(|item| item.state == McpCheckItemState::Ready)
        );
    }
}

#[test]
fn reports_invalid_plugin_files_without_hiding_other_checks() {
    let (_dir, connections, settings) = setup();
    let config = settings
        .clis
        .iter()
        .find(|config| config.id == CliId::Antigravity)
        .unwrap();
    connections
        .install(
            &settings,
            request(&connections, &settings, CliId::Antigravity),
        )
        .unwrap();
    let plugin_dir = connections.home.join(".gemini/config/plugins/pivor");
    for (relative, id) in [
        ("plugin.json", "plugin_manifest"),
        ("skills/pivor/SKILL.md", "plugin_skill"),
    ] {
        let path = plugin_dir.join(relative);
        let original = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        let invalid = connections.inspect(config);
        assert_eq!(invalid.state, "invalid");
        assert_eq!(invalid.items.len(), 4);
        assert_eq!(check_item(&invalid, id).state, McpCheckItemState::Invalid);
        assert_eq!(
            check_item(&invalid, "mcp_config").state,
            McpCheckItemState::Ready
        );
        std::fs::remove_dir(&path).unwrap();
        std::fs::write(&path, &original).unwrap();
        #[cfg(unix)]
        {
            let target = connections.home.join("asset-target");
            std::fs::write(&target, &original).unwrap();
            std::fs::remove_file(&path).unwrap();
            std::os::unix::fs::symlink(&target, &path).unwrap();
            let invalid = connections.inspect(config);
            assert_eq!(check_item(&invalid, id).state, McpCheckItemState::Invalid);
            assert_eq!(std::fs::read(&target).unwrap(), original);
            std::fs::remove_file(&path).unwrap();
            std::fs::write(&path, original).unwrap();
        }
    }
}

#[test]
fn installs_the_deepseek_skill_with_the_web_profile_patch() {
    let (_dir, connections, settings) = setup();
    let id = CliId::Deepseek;
    let config = settings.clis.iter().find(|cli| cli.id == id).unwrap();
    let skill = connections.home.join(".dsh/skills/pivor/SKILL.md");
    let missing = connections.inspect(config);
    assert_eq!(missing.items.len(), 2);
    assert_eq!(
        check_item(&missing, "plugin_skill").state,
        McpCheckItemState::Missing
    );
    assert_eq!(
        check_item(&missing, "plugin_skill")
            .path
            .as_deref()
            .map(Path::new),
        Some(skill.as_path())
    );
    let installed = connections
        .install(&settings, request(&connections, &settings, id))
        .unwrap();
    assert!(installed.changed);
    assert!(installed.client.tracks_client);
    assert_eq!(
        std::fs::read(&skill).unwrap(),
        connections.targets[&id].plugins[0].contents
    );
    assert!(connections.path(id).exists());
    let repeated = connections
        .install(&settings, request(&connections, &settings, id))
        .unwrap();
    assert!(!repeated.changed);
    assert!(repeated.backup_path.is_none());
    std::fs::write(&skill, "stale\n").unwrap();
    let outdated = connections.inspect(config);
    assert_eq!(outdated.state, "installed");
    assert!(!outdated.tracks_client);
    assert_eq!(
        check_item(&outdated, "plugin_skill").state,
        McpCheckItemState::Outdated
    );
    assert_eq!(
        check_item(&outdated, "mcp_config").state,
        McpCheckItemState::Ready
    );
}

#[test]
fn installs_and_updates_the_zcode_skill_alongside_the_shared_config() {
    let (_dir, connections, settings) = setup();
    let id = CliId::Zcode;
    let config = settings.clis.iter().find(|cli| cli.id == id).unwrap();
    let path = connections.path(id);
    let original = r#"{"theme":"dark"}"#;
    put(&path, original);
    let shared = connections.home.join(".agents/mcp.json");
    let shared_original = json!({
        "mcpServers": {
            "pivor": connections.server(id),
            "other": {"command": "keep"},
        },
    })
    .to_string();
    put(&shared, &shared_original);
    let skill = connections.home.join(".zcode/skills/pivor/SKILL.md");
    let template = connections.targets[&id].plugins[0].contents.clone();
    let missing = connections.inspect(config);
    assert_eq!(missing.state, "installed");
    assert!(!missing.tracks_client);
    assert_eq!(
        check_item(&missing, "mcp_config").state,
        McpCheckItemState::Outdated
    );
    assert_eq!(
        check_item(&missing, "plugin_skill").state,
        McpCheckItemState::Missing
    );
    assert_eq!(
        check_item(&missing, "plugin_skill").path.as_deref(),
        skill.to_str()
    );
    let installed = connections
        .install(&settings, request(&connections, &settings, id))
        .unwrap();
    assert!(installed.changed);
    assert!(installed.client.tracks_client);
    assert_eq!(
        std::fs::read(installed.backup_path.unwrap()).unwrap(),
        original.as_bytes()
    );
    assert_eq!(std::fs::read(&skill).unwrap(), template);
    let native: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(native["theme"], "dark");
    assert_eq!(native["mcp"]["servers"]["other"]["command"], "keep");
    assert_eq!(native["mcp"]["servers"]["pivor"], connections.server(id));
    let native = std::fs::read(&path).unwrap();
    let repeated = connections
        .install(&settings, request(&connections, &settings, id))
        .unwrap();
    assert!(!repeated.changed);
    assert!(repeated.backup_path.is_none());
    let stale_request = request(&connections, &settings, id);
    std::fs::write(&skill, "stale\n").unwrap();
    assert_eq!(
        connections
            .install(&settings, stale_request)
            .unwrap_err()
            .code,
        "config_changed"
    );
    assert_eq!(std::fs::read_to_string(&skill).unwrap(), "stale\n");
    let outdated = connections.inspect(config);
    assert_eq!(outdated.state, "installed");
    assert!(!outdated.tracks_client);
    assert_eq!(
        check_item(&outdated, "plugin_skill").state,
        McpCheckItemState::Outdated
    );
    assert_eq!(
        check_item(&outdated, "mcp_config").state,
        McpCheckItemState::Ready
    );
    let synced = connections
        .install(&settings, request(&connections, &settings, id))
        .unwrap();
    assert!(synced.changed);
    assert!(synced.backup_path.is_none());
    assert!(synced.client.tracks_client);
    assert_eq!(std::fs::read(&path).unwrap(), native);
    assert_eq!(std::fs::read(&skill).unwrap(), template);
    assert_eq!(std::fs::read_to_string(&shared).unwrap(), shared_original);
}

#[test]
fn installs_and_verifies_hermes_config_and_skill() {
    let (_dir, connections, settings) = setup();
    let id = CliId::Hermes;
    let path = connections.path(id);
    let skill = connections.home.join(".hermes/skills/pivor/SKILL.md");
    let config = settings.clis.iter().find(|cli| cli.id == id).unwrap();
    let missing = connections.inspect(config);
    assert_eq!(path, connections.home.join(".hermes/config.yaml"));
    let item = check_item(&missing, "plugin_skill");
    assert_eq!(item.state, McpCheckItemState::Missing);
    assert_eq!(item.path.as_deref().map(Path::new), Some(skill.as_path()));

    let installed = connections
        .install(&settings, request(&connections, &settings, id))
        .unwrap();
    assert!(installed.changed);
    assert!(installed.backup_path.is_none());
    assert!(installed.client.tracks_client);
    for item in &installed.client.items {
        assert_eq!(item.state, McpCheckItemState::Ready);
    }
    let yaml: serde_yaml_ng::Value =
        serde_yaml_ng::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        yaml["mcp_servers"]["pivor"],
        serde_yaml_ng::to_value(connections.server(id)).unwrap()
    );
    let template = std::fs::read_to_string(&skill).unwrap();
    let (frontmatter, body) = template
        .strip_prefix("---\n")
        .unwrap()
        .split_once("\n---\n")
        .unwrap();
    let frontmatter: serde_yaml_ng::Value = serde_yaml_ng::from_str(frontmatter).unwrap();
    assert_eq!(frontmatter["name"], "pivor");
    let description = frontmatter["description"].as_str().unwrap();
    assert!(description.contains("Pivor MCP"));
    assert!(description.contains("Agent"));
    assert!(description.chars().count() <= 60);
    assert!(!template.contains("{{SKILL_VERSION}}"));
    for tool in [
        "agent_list",
        "agent_id",
        "task_start",
        "task_resume",
        "task_handoff",
        "wait_command",
        "task_result",
    ] {
        assert!(body.contains(tool));
    }
    let timestamp = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    for file in [&path, &skill] {
        std::fs::File::options()
            .write(true)
            .open(file)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(timestamp))
            .unwrap();
    }
    let repeated = connections
        .install(&settings, request(&connections, &settings, id))
        .unwrap();
    assert!(!repeated.changed);
    assert!(repeated.backup_path.is_none());
    for file in [&path, &skill] {
        assert_eq!(file.metadata().unwrap().modified().unwrap(), timestamp);
    }
}

#[test]
fn repairs_hermes_skill_with_revision_check_and_backup() {
    let (_dir, connections, settings) = setup();
    let id = CliId::Hermes;
    let path = connections.path(id);
    let skill = connections.home.join(".hermes/skills/pivor/SKILL.md");
    let other_skill = connections.home.join(".hermes/skills/other/SKILL.md");
    put(&other_skill, "Other skill\n");
    let original =
        adapters::merge_mcp_config(id, b"model: custom\n", &connections.server(id), false)
            .unwrap()
            .0;
    std::fs::write(&path, &original).unwrap();
    let config = settings.clis.iter().find(|cli| cli.id == id).unwrap();
    let missing = connections.inspect(config);
    assert_eq!(missing.state, "installed");
    assert!(!missing.tracks_client);
    assert_eq!(
        check_item(&missing, "plugin_skill").state,
        McpCheckItemState::Missing
    );
    let stale_request = request(&connections, &settings, id);
    put(&skill, "");
    assert_eq!(
        connections
            .install(&settings, stale_request)
            .unwrap_err()
            .code,
        "config_changed"
    );
    assert!(std::fs::read(&skill).unwrap().is_empty());
    let outdated = connections.inspect(config);
    assert_eq!(outdated.state, "installed");
    assert!(!outdated.tracks_client);
    assert_eq!(
        check_item(&outdated, "mcp_config").state,
        McpCheckItemState::Ready
    );
    assert_eq!(
        check_item(&outdated, "plugin_skill").state,
        McpCheckItemState::Outdated
    );
    let stale_request = request(&connections, &settings, id);
    let previous_skill = "Old skill\n";
    put(&skill, previous_skill);
    assert_eq!(
        connections
            .install(&settings, stale_request)
            .unwrap_err()
            .code,
        "config_changed"
    );
    assert_eq!(std::fs::read_to_string(&skill).unwrap(), previous_skill);

    let updated = connections
        .install(&settings, request(&connections, &settings, id))
        .unwrap();
    assert!(updated.changed);
    assert!(updated.client.tracks_client);
    let backup_path = PathBuf::from(updated.backup_path.unwrap());
    assert_eq!(backup_path.parent(), skill.parent());
    assert_eq!(
        std::fs::read_to_string(backup_path).unwrap(),
        previous_skill
    );
    let template = std::fs::read(&skill).unwrap();
    assert_eq!(template, connections.targets[&id].plugins[0].contents);
    std::fs::remove_file(&skill).unwrap();
    let restored = connections
        .install(&settings, request(&connections, &settings, id))
        .unwrap();
    assert!(restored.changed);
    assert!(restored.backup_path.is_none());
    assert!(restored.client.tracks_client);
    assert_eq!(std::fs::read(&skill).unwrap(), template);
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert_eq!(
        std::fs::read_to_string(other_skill).unwrap(),
        "Other skill\n"
    );
}

#[test]
fn installs_and_updates_the_codex_skill_without_rewriting_matching_mcp() {
    let (_dir, connections, settings) = setup();
    let id = CliId::Codex;
    let config = settings.clis.iter().find(|cli| cli.id == id).unwrap();
    let path = connections.path(id);
    let original = adapters::merge_mcp_config(
        id,
        b"model = \"example\"\n[mcp_servers.other]\ncommand = \"other\"\n",
        &connections.server(id),
        false,
    )
    .unwrap()
    .0;
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, &original).unwrap();
    let skill = connections.home.join(".codex/skills/pivor/SKILL.md");
    let other_skill = connections.home.join(".codex/skills/other/SKILL.md");
    put(&other_skill, "keep\n");
    let missing = connections.inspect(config);
    assert_eq!(missing.state, "installed");
    assert!(!missing.tracks_client);
    assert_eq!(missing.items.len(), 2);
    assert_eq!(
        check_item(&missing, "mcp_config").state,
        McpCheckItemState::Ready
    );
    assert_eq!(
        check_item(&missing, "plugin_skill").state,
        McpCheckItemState::Missing
    );
    assert_eq!(
        check_item(&missing, "plugin_skill")
            .path
            .as_deref()
            .map(Path::new),
        Some(skill.as_path())
    );
    let installed = connections
        .install(&settings, request(&connections, &settings, id))
        .unwrap();
    assert!(installed.changed);
    assert!(installed.client.tracks_client);
    let contents = std::fs::read(&skill).unwrap();
    assert_eq!(contents, connections.targets[&id].plugins[0].contents);
    assert_eq!(std::fs::read(&path).unwrap(), original);
    let repeated = connections
        .install(&settings, request(&connections, &settings, id))
        .unwrap();
    assert!(!repeated.changed);
    assert!(repeated.backup_path.is_none());
    let stale_request = request(&connections, &settings, id);
    put(&skill, "stale\n");
    let error = connections.install(&settings, stale_request).unwrap_err();
    assert_eq!(error.code, "config_changed");
    assert_eq!(std::fs::read_to_string(&skill).unwrap(), "stale\n");
    let outdated = connections.inspect(config);
    assert!(!outdated.tracks_client);
    assert_eq!(
        check_item(&outdated, "plugin_skill").state,
        McpCheckItemState::Outdated
    );
    let updated = connections
        .install(&settings, request(&connections, &settings, id))
        .unwrap();
    assert!(updated.changed);
    assert!(updated.client.tracks_client);
    assert_eq!(std::fs::read(&skill).unwrap(), contents);
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert_eq!(std::fs::read_to_string(other_skill).unwrap(), "keep\n");
}

#[tokio::test]
async fn scan_and_execution_agree_when_an_explicit_path_is_missing() {
    let (_dir, mut connections, mut settings) = setup();
    let default = connections
        .home
        .join(if cfg!(windows) { "codex.exe" } else { "codex" });
    std::fs::copy(&connections.executable, &default).unwrap();
    connections.environment = Arc::new(ExecutableEnvironment::from_paths([connections
        .home
        .clone()]));
    let cli = settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Codex)
        .unwrap();
    cli.executable = connections
        .home
        .join("removed/codex")
        .to_string_lossy()
        .into_owned();
    let availability = crate::clis::inspect_cli_availability(
        cli.clone(),
        &connections.environment,
        Default::default(),
    )
    .await;
    let scanned = connections
        .scan(&settings)
        .into_iter()
        .find(|client| client.id == CliId::Codex)
        .unwrap();
    assert!(availability.resolved_path.is_none());
    assert!(scanned.executable.is_none());
    assert!(!scanned.detected);
}

#[test]
fn preserves_settings_and_servers_and_is_idempotent_in_all_formats() {
    let (_dir, connections, settings) = setup();
    for (id, original) in [
        (
            CliId::Codex,
            "model = \"example\"\n[mcp_servers.other]\ncommand = \"other\"\n",
        ),
        (
            CliId::Antigravity,
            r#"{"theme":"dark","mcpServers":{"other":{"url":"https://example.com"}}}"#,
        ),
        (
            CliId::Zcode,
            r#"{"theme":"dark","mcp":{"servers":{"other":{"command":"other"}}}}"#,
        ),
        (
            CliId::Hermes,
            "model: example\nmcp_servers:\n  other:\n    command: other\n",
        ),
    ] {
        let path = connections.path(id);
        put(&path, original);
        let result = connections
            .install(&settings, request(&connections, &settings, id))
            .unwrap();
        assert!(result.changed);
        assert_eq!(result.client.state, "installed");
        assert_eq!(
            std::fs::read(result.backup_path.unwrap()).unwrap(),
            original.as_bytes()
        );
        let installed = std::fs::read_to_string(&path).unwrap();
        if id == CliId::Codex {
            let doc = installed.parse::<DocumentMut>().unwrap();
            assert_eq!(doc["model"].as_str(), Some("example"));
            assert_eq!(
                doc["mcp_servers"]["other"]["command"].as_str(),
                Some("other")
            );
            assert_eq!(
                doc["mcp_servers"]["pivor"]["args"]
                    .as_array()
                    .unwrap()
                    .get(1)
                    .unwrap()
                    .as_str(),
                connections.data_dir.to_str()
            );
        } else if id == CliId::Hermes {
            let doc: serde_yaml_ng::Value = serde_yaml_ng::from_str(&installed).unwrap();
            assert_eq!(doc["model"], "example");
            assert_eq!(doc["mcp_servers"]["other"]["command"], "other");
            assert_eq!(
                doc["mcp_servers"]["pivor"],
                serde_yaml_ng::to_value(connections.server(id)).unwrap()
            );
        } else {
            let doc: Value = serde_json::from_str(&installed).unwrap();
            assert_eq!(doc["theme"], "dark");
            let servers = if id == CliId::Zcode {
                &doc["mcp"]["servers"]
            } else {
                &doc["mcpServers"]
            };
            let server_key = if id == CliId::Antigravity {
                "mcp"
            } else {
                "pivor"
            };
            assert!(servers.get("other").is_some());
            assert_eq!(servers[server_key], connections.server(id));
        }
        let second = connections
            .install(&settings, request(&connections, &settings, id))
            .unwrap();
        assert!(!second.changed);
        assert!(second.backup_path.is_none());
        assert_eq!(std::fs::read_to_string(path).unwrap(), installed);
    }
}

#[test]
fn refuses_invalid_and_changed_configs_and_requires_explicit_replacement() {
    let (_dir, connections, settings) = setup();
    for (id, invalid) in [
        (CliId::Codex, "mcp_servers = 3"),
        (CliId::Antigravity, "{bad"),
        (CliId::Zcode, r#"{"mcp":null}"#),
    ] {
        let path = connections.path(id);
        put(&path, invalid);
        let error = connections
            .install(&settings, request(&connections, &settings, id))
            .unwrap_err();
        assert_eq!(error.code, "invalid_config");
        assert_eq!(std::fs::read_to_string(path).unwrap(), invalid);
    }
    let path = connections.path(CliId::Antigravity);
    put(&path, "{}");
    let stale = request(&connections, &settings, CliId::Antigravity);
    put(&path, r#"{"newSetting":true}"#);
    assert_eq!(
        connections.install(&settings, stale).unwrap_err().code,
        "config_changed"
    );
    put(&path, r#"{"mcpServers":{"pivor":{"command":"custom"}}}"#);
    let mut install = request(&connections, &settings, CliId::Antigravity);
    assert_eq!(
        connections
            .install(&settings, install.clone())
            .unwrap_err()
            .code,
        "mcp_conflict"
    );
    install.replace = true;
    assert!(connections.install(&settings, install).unwrap().changed);
}

#[test]
fn upgrades_legacy_harness_plugin_only_with_explicit_replacement() {
    let (_dir, connections, settings) = setup();
    let id = CliId::Deepseek;
    let path = connections.path(id);
    let original = "- insert:\n    - id: pivor-mcp\n      name: '@deepseek-ai/dsh-mcp-manager/server'\n      config:\n        serverName: pivor\n        command: old\n";
    put(&path, original);
    let status = connections
        .scan(&settings)
        .into_iter()
        .find(|client| client.id == id)
        .unwrap();
    assert_eq!(status.state, "conflict");
    assert_eq!(
        check_item(&status, "mcp_config").state,
        McpCheckItemState::Conflict
    );
    assert!(
        check_item(&status, "mcp_config")
            .detail
            .contains("dsh-mcp-client")
    );
    assert!(
        check_item(&status, "mcp_config")
            .detail
            .contains("legacy @deepseek-ai/dsh-mcp-manager/server")
    );
    let mut install = request(&connections, &settings, id);
    assert_eq!(
        connections
            .install(&settings, install.clone())
            .unwrap_err()
            .code,
        "mcp_conflict"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    install.replace = true;
    let result = connections.install(&settings, install).unwrap();
    assert!(result.changed);
    assert_eq!(result.client.state, "installed");
    assert_eq!(
        check_item(&result.client, "mcp_config").state,
        McpCheckItemState::Ready
    );
    assert_eq!(
        std::fs::read_to_string(result.backup_path.unwrap()).unwrap(),
        original
    );
    let installed: serde_yaml_ng::Value =
        serde_yaml_ng::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(
        installed[0]["insert"][0]["name"],
        "@deepseek-ai/dsh-mcp-client"
    );
    assert_eq!(installed[0]["insert"][0]["config"]["serverName"], "pivor");
    assert_eq!(installed[0]["insert"][0]["config"]["transport"], "stdio");
    let server = connections.server(id);
    for field in ["command", "args"] {
        assert_eq!(
            installed[0]["insert"][0]["config"][field],
            serde_yaml_ng::to_value(&server[field]).unwrap()
        );
    }
}

#[test]
fn carries_zcode_shared_servers_forward_without_modifying_the_shared_file() {
    let (_dir, connections, settings) = setup();
    let shared = connections.home.join(".agents/mcp.json");
    let original = r#"{"mcpServers":{"shared":{"command":"keep"}}}"#;
    put(&shared, original);
    let zcode = settings
        .clis
        .iter()
        .find(|cli| cli.id == CliId::Zcode)
        .unwrap();
    let status = connections.inspect(zcode);
    let item = check_item(&status, "mcp_config");
    assert_eq!(item.state, McpCheckItemState::Missing);
    assert!(
        item.detail
            .contains("preserves the servers in the shared file")
    );
    assert!(item.detail.contains(shared.to_str().unwrap()));
    let stale = request(&connections, &settings, CliId::Zcode);
    put(
        &shared,
        r#"{"mcpServers":{"shared":{"command":"updated"}}}"#,
    );
    assert_eq!(
        connections.install(&settings, stale).unwrap_err().code,
        "config_changed"
    );
    put(&shared, original);
    connections
        .install(&settings, request(&connections, &settings, CliId::Zcode))
        .unwrap();
    let doc: Value =
        serde_json::from_slice(&std::fs::read(connections.path(CliId::Zcode)).unwrap()).unwrap();
    assert_eq!(doc["mcp"]["servers"]["shared"]["command"], "keep");
    assert!(doc["mcp"]["servers"].get("pivor").is_some());
    assert_eq!(std::fs::read_to_string(shared).unwrap(), original);
}

#[test]
fn creates_missing_files_without_backups() {
    let (_dir, connections, settings) = setup();
    for id in CliId::ALL {
        let result = connections
            .install(&settings, request(&connections, &settings, id))
            .unwrap();
        assert!(result.changed);
        assert!(result.backup_path.is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(connections.path(id))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }
}

#[test]
fn upgrades_only_exact_legacy_configs_and_preserves_backup() {
    let (_dir, connections, settings) = setup();
    for id in CliId::ALL {
        let legacy = adapters::merge_mcp_config(id, &[], &connections.legacy_server(), false)
            .unwrap()
            .0;
        let path = connections.path(id);
        put(&path, std::str::from_utf8(&legacy).unwrap());
        let status = connections
            .scan(&settings)
            .into_iter()
            .find(|client| client.id == id)
            .unwrap();
        assert_eq!(status.state, "installed");
        assert!(!status.tracks_client);
        assert_eq!(
            check_item(&status, "mcp_config").state,
            McpCheckItemState::Outdated
        );
        assert!(
            connections
                .diagnostic_target(
                    &settings,
                    &DiagnoseMcpRequest {
                        target_cli_id: id,
                        expected_revision: status.revision
                    }
                )
                .is_ok()
        );
        let result = connections
            .install(&settings, request(&connections, &settings, id))
            .unwrap();
        assert!(result.changed);
        assert!(result.client.tracks_client);
        assert_ne!(status.config_key, result.client.config_key);
        assert_eq!(std::fs::read(result.backup_path.unwrap()).unwrap(), legacy);
    }
}

#[cfg(unix)]
#[test]
fn refuses_symlink_config_files() {
    let (_dir, connections, settings) = setup();
    let target = connections.home.join("target.json");
    put(&target, "{}");
    let path = connections.path(CliId::Antigravity);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert_eq!(
        connections
            .install(
                &settings,
                request(&connections, &settings, CliId::Antigravity)
            )
            .unwrap_err()
            .code,
        "invalid_config"
    );
    assert_eq!(std::fs::read_to_string(target).unwrap(), "{}");
}

#[test]
fn antigravity_installs_plugin_bundle_syncs_assets_and_cleans_legacy_globals() {
    let (_dir, connections, settings) = setup();
    let config_json = connections.home.join(".gemini/config/config.json");
    let original_config_json = r#"{"userSetting":true}"#;
    put(&config_json, original_config_json);
    let legacy_antigravity = connections.home.join(".gemini/antigravity/mcp_config.json");
    let legacy_config = connections.home.join(".gemini/config/mcp_config.json");
    let legacy_body = r#"{"mcpServers":{"keep":{"command":"keep"},"pivor":{"command":"old"}}}"#;
    put(&legacy_antigravity, legacy_body);
    put(&legacy_config, legacy_body);

    let scanned = connections
        .scan(&settings)
        .into_iter()
        .find(|item| item.id == CliId::Antigravity)
        .unwrap();
    assert_eq!(scanned.state, "ready");
    assert!(scanned.detail.contains("duplicate"));
    let dedup = check_item(&scanned, "legacy_global_dedup");
    assert_eq!(dedup.state, McpCheckItemState::Outdated);
    assert!(
        dedup
            .detail
            .contains("backs up and removes them automatically")
    );
    let paths = dedup.path.as_ref().unwrap();
    for path in [&legacy_antigravity, &legacy_config] {
        assert!(paths.contains(path.to_str().unwrap()));
    }

    let installed = connections
        .install(
            &settings,
            request(&connections, &settings, CliId::Antigravity),
        )
        .unwrap();
    assert!(installed.changed);
    assert_eq!(installed.client.state, "installed");
    assert!(installed.client.tracks_client);
    assert!(installed.backup_path.is_some());
    assert_eq!(installed.client.items.len(), 4);
    assert!(
        installed
            .client
            .items
            .iter()
            .all(|item| item.state == McpCheckItemState::Ready)
    );

    let plugin_dir = connections.home.join(".gemini/config/plugins/pivor");
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(plugin_dir.join("plugin.json")).unwrap()).unwrap();
    assert_eq!(manifest["name"], "pivor");
    assert_eq!(manifest["version"], env!("CARGO_PKG_VERSION"));
    let mcp_config: Value =
        serde_json::from_slice(&std::fs::read(plugin_dir.join("mcp_config.json")).unwrap())
            .unwrap();
    assert_eq!(
        mcp_config["mcpServers"]["mcp"],
        connections.server(CliId::Antigravity)
    );
    assert!(mcp_config["mcpServers"].get("pivor").is_none());
    let skill = std::fs::read_to_string(plugin_dir.join("skills/pivor/SKILL.md")).unwrap();
    assert!(!plugin_dir.join("agents/pivor.md").exists());
    assert!(skill.contains("pivor_mcp"));
    assert!(!skill.contains("pivor_pivor"));
    assert!(skill.contains("wait_command"));
    assert!(skill.contains("permission"));
    assert!(!skill.contains("{{SKILL_VERSION}}"));

    let legacy_subagent = plugin_dir.join("agents/pivor.md");
    put(&legacy_subagent, "legacy subagent");
    let with_obsolete = connections.inspect(
        settings
            .clis
            .iter()
            .find(|item| item.id == CliId::Antigravity)
            .unwrap(),
    );
    assert_eq!(with_obsolete.state, "installed");
    assert!(!with_obsolete.tracks_client);
    assert_eq!(
        check_item(&with_obsolete, "obsolete_plugin_files").state,
        McpCheckItemState::Outdated
    );
    let cleaned = connections
        .install(
            &settings,
            request(&connections, &settings, CliId::Antigravity),
        )
        .unwrap();
    assert!(cleaned.changed);
    assert!(!legacy_subagent.exists());
    assert!(!plugin_dir.join("agents").exists());
    assert_eq!(cleaned.client.items.len(), 4);
    assert!(cleaned.client.tracks_client);

    for legacy in [&legacy_antigravity, &legacy_config] {
        let doc: Value = serde_json::from_slice(&std::fs::read(legacy).unwrap()).unwrap();
        assert!(doc["mcpServers"].get("pivor").is_none());
        assert_eq!(doc["mcpServers"]["keep"]["command"], "keep");
    }
    assert_eq!(
        std::fs::read_to_string(&config_json).unwrap(),
        original_config_json
    );

    let repeated = connections
        .install(
            &settings,
            request(&connections, &settings, CliId::Antigravity),
        )
        .unwrap();
    assert!(!repeated.changed);
    assert!(repeated.backup_path.is_none());

    put(&legacy_antigravity, legacy_body);
    let leftover = connections
        .scan(&settings)
        .into_iter()
        .find(|item| item.id == CliId::Antigravity)
        .unwrap();
    assert_eq!(leftover.state, "installed");
    assert!(!leftover.tracks_client);
    assert_eq!(
        check_item(&leftover, "mcp_config").state,
        McpCheckItemState::Ready
    );
    assert_eq!(
        check_item(&leftover, "legacy_global_dedup").state,
        McpCheckItemState::Outdated
    );
    connections
        .install(
            &settings,
            request(&connections, &settings, CliId::Antigravity),
        )
        .unwrap();

    std::fs::write(
        plugin_dir.join("plugin.json"),
        r#"{"name":"pivor","version":"0.0.1"}"#,
    )
    .unwrap();
    let outdated = connections
        .scan(&settings)
        .into_iter()
        .find(|item| item.id == CliId::Antigravity)
        .unwrap();
    assert_eq!(outdated.state, "installed");
    assert!(!outdated.tracks_client);

    let synced = connections
        .install(
            &settings,
            request(&connections, &settings, CliId::Antigravity),
        )
        .unwrap();
    assert!(synced.changed);
    assert!(synced.client.tracks_client);
    let updated_manifest: Value =
        serde_json::from_slice(&std::fs::read(plugin_dir.join("plugin.json")).unwrap()).unwrap();
    assert_eq!(updated_manifest["version"], env!("CARGO_PKG_VERSION"));

    let legacy_plugin_mcp = json!({
        "mcpServers": {
            "keep": {"command": "keep"},
            "pivor": connections.server(CliId::Antigravity),
        }
    });
    put(
        &plugin_dir.join("mcp_config.json"),
        &serde_json::to_string_pretty(&legacy_plugin_mcp).unwrap(),
    );
    let legacy_key = connections
        .scan(&settings)
        .into_iter()
        .find(|item| item.id == CliId::Antigravity)
        .unwrap();
    assert_eq!(legacy_key.state, "ready");
    let migrated = connections
        .install(
            &settings,
            request(&connections, &settings, CliId::Antigravity),
        )
        .unwrap();
    assert!(migrated.changed);
    assert_eq!(migrated.client.state, "installed");
    assert!(migrated.client.tracks_client);
    let migrated_mcp: Value =
        serde_json::from_slice(&std::fs::read(plugin_dir.join("mcp_config.json")).unwrap())
            .unwrap();
    assert_eq!(migrated_mcp["mcpServers"]["keep"]["command"], "keep");
    assert_eq!(
        migrated_mcp["mcpServers"]["mcp"],
        connections.server(CliId::Antigravity)
    );
    assert!(migrated_mcp["mcpServers"].get("pivor").is_none());
}
