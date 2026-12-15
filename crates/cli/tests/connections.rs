use pivor_client::ServiceClient;
use pivor_core::*;
use pivor_service::mcp::tools_match_contract;
use rmcp::ServiceExt;
use std::{path::Path, process::Stdio, time::Duration};
use tokio::process::Command;

fn cli(data: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_pivor"));
    command.arg("--data-dir").arg(data);
    command
}

#[tokio::test]
async fn cli_and_http_share_scanning_installation_and_revision_checks() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let home = dir.path().join("clients");
    let mut server = cli(&data)
        .arg("serve")
        .env("PIVOR_CLIENT_HOME", &home)
        .env(
            "CODEX_HOME",
            dir.path().join("real-codex-must-stay-untouched"),
        )
        .env(
            "HERMES_HOME",
            dir.path().join("real-hermes-must-stay-untouched"),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let client = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(client) = ServiceClient::discover(&data).await {
                break client;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap();
    let mut settings = Settings::default();
    for cli in &mut settings.clis {
        cli.executable = env!("CARGO_BIN_EXE_pivor").into();
    }
    client.save_settings(&settings).await.unwrap();
    let scan = cli(&data)
        .args(["connect", "--scan"])
        .output()
        .await
        .unwrap();
    assert!(
        scan.status.success(),
        "{}",
        String::from_utf8_lossy(&scan.stderr)
    );
    let clients: Vec<McpClientStatus> = serde_json::from_slice(&scan.stdout).unwrap();
    assert_eq!(clients.len(), CliId::ALL.len());
    assert_eq!(
        Path::new(
            &clients
                .iter()
                .find(|client| client.id == CliId::Hermes)
                .unwrap()
                .config_path
        ),
        home.join(".hermes/config.yaml")
    );
    assert!(clients.iter().all(|item| item.detected
        && item.state == "ready"
        && Path::new(&item.config_path).starts_with(&home)));
    for status in &clients {
        assert_eq!(status.items[0].id, "mcp_config");
        assert_eq!(status.items[0].state, McpCheckItemState::Missing);
        assert_eq!(
            status.items.len(),
            match status.id {
                CliId::Antigravity => 4,
                _ => 2,
            }
        );
    }
    let deepseek = clients
        .iter()
        .find(|client| client.id == CliId::Deepseek)
        .unwrap();
    let skill = deepseek
        .items
        .iter()
        .find(|item| item.id == "plugin_skill")
        .unwrap();
    assert_eq!(
        Path::new(skill.path.as_deref().unwrap()),
        home.join(".dsh/skills/pivor/SKILL.md")
    );
    let zcode_skill = home.join(".zcode/skills/pivor/SKILL.md");
    let zcode = clients
        .iter()
        .find(|client| client.id == CliId::Zcode)
        .unwrap();
    let skill = zcode
        .items
        .iter()
        .find(|item| item.id == "plugin_skill")
        .unwrap();
    assert_eq!(Path::new(skill.path.as_deref().unwrap()), zcode_skill);
    let hermes_skill = home.join(".hermes/skills/pivor/SKILL.md");
    let hermes = clients
        .iter()
        .find(|client| client.id == CliId::Hermes)
        .unwrap();
    let skill = hermes
        .items
        .iter()
        .find(|item| item.id == "plugin_skill")
        .unwrap();
    assert_eq!(skill.state, McpCheckItemState::Missing);
    assert_eq!(Path::new(skill.path.as_deref().unwrap()), hermes_skill);
    let claude = clients
        .iter()
        .find(|client| client.id == CliId::Claude)
        .unwrap();
    assert_eq!(claude.id.display_name(), "Claude Code");
    assert_eq!(Path::new(&claude.config_path), home.join(".claude.json"));
    let claude_skill = home.join(".claude/skills/pivor/SKILL.md");
    assert_eq!(
        Path::new(
            claude
                .items
                .iter()
                .find(|item| item.id == "plugin_skill")
                .unwrap()
                .path
                .as_deref()
                .unwrap()
        ),
        claude_skill
    );
    for id in [
        "codex",
        "antigravity",
        "zcode",
        "deepseek",
        "hermes",
        "claude",
    ] {
        let installed = cli(&data)
            .args(["connect", "--client", id])
            .output()
            .await
            .unwrap();
        assert!(
            installed.status.success(),
            "{}",
            String::from_utf8_lossy(&installed.stderr)
        );
        let result: InstallMcpResult = serde_json::from_slice(&installed.stdout).unwrap();
        assert!(result.changed);
        assert_eq!(result.client.state, "installed");
        assert!(
            result
                .client
                .items
                .iter()
                .all(|item| item.state == McpCheckItemState::Ready)
        );
        assert!(result.backup_path.is_none());
        let repeated = client
            .install_mcp(&InstallMcpRequest {
                target_cli_id: result.client.id,
                expected_revision: result.client.revision,
                replace: false,
                confirm_target: false,
            })
            .await
            .unwrap();
        assert!(!repeated.changed);
        let checked = client
            .check_mcp(&DiagnoseMcpRequest {
                target_cli_id: repeated.client.id,
                expected_revision: repeated.client.revision,
            })
            .await
            .unwrap();
        let protocol = checked.diagnostics.protocol.unwrap();
        assert!(protocol.passed, "{}: {}", id, protocol.detail);
        assert!(checked.diagnostics.connection.is_none());
        assert!(checked.diagnostics.task.is_none());
    }
    assert!(zcode_skill.is_file());
    assert!(claude_skill.is_file());
    let claude_config: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.join(".claude.json")).unwrap()).unwrap();
    assert_eq!(claude_config["mcpServers"]["pivor"]["type"], "stdio");
    assert!(
        claude_config["mcpServers"]["pivor"]["args"]
            .as_array()
            .unwrap()
            .windows(2)
            .any(|args| args == ["--client", "claude"])
    );
    let sessions = cli(&data)
        .args(["sessions", "--cli", "claude"])
        .output()
        .await
        .unwrap();
    assert!(
        sessions.status.success(),
        "{}",
        String::from_utf8_lossy(&sessions.stderr)
    );
    let doctor = cli(&data).arg("doctor").output().await.unwrap();
    assert!(
        doctor.status.success(),
        "{}",
        String::from_utf8_lossy(&doctor.stderr)
    );
    assert!(String::from_utf8_lossy(&doctor.stdout).contains("claude"));
    let hermes_template = std::fs::read(&hermes_skill).unwrap();
    std::fs::write(&hermes_skill, "Old skill\n").unwrap();
    let updated = cli(&data)
        .args(["connect", "--client", "hermes"])
        .output()
        .await
        .unwrap();
    assert!(
        updated.status.success(),
        "{}",
        String::from_utf8_lossy(&updated.stderr)
    );
    let updated: InstallMcpResult = serde_json::from_slice(&updated.stdout).unwrap();
    assert!(updated.changed);
    assert!(updated.client.tracks_client);
    assert_eq!(std::fs::read(&hermes_skill).unwrap(), hermes_template);
    assert_eq!(
        std::fs::read_to_string(updated.backup_path.unwrap()).unwrap(),
        "Old skill\n"
    );
    assert!(!dir.path().join("real-hermes-must-stay-untouched").exists());
    let codex_skill = home.join(".codex/skills/pivor/SKILL.md");
    assert!(codex_skill.is_file());
    let codex = client
        .connections()
        .await
        .unwrap()
        .into_iter()
        .find(|status| status.id == CliId::Codex)
        .unwrap();
    let skill = codex
        .items
        .iter()
        .find(|item| item.id == "plugin_skill")
        .unwrap();
    assert_eq!(Path::new(skill.path.as_deref().unwrap()), codex_skill);
    assert!(!dir.path().join("real-codex-must-stay-untouched").exists());
    assert!(client.connection_history().await.unwrap().is_empty());
    let scan = cli(&data)
        .args(["connect", "--scan"])
        .output()
        .await
        .unwrap();
    assert!(scan.status.success());
    let scanned: serde_json::Value = serde_json::from_slice(&scan.stdout).unwrap();
    let http: serde_json::Value =
        serde_json::to_value(client.connections().await.unwrap()).unwrap();
    assert_eq!(scanned, http);
    for status in scanned.as_array().unwrap() {
        for item in status["items"].as_array().unwrap() {
            assert_eq!(item["state"], "ready");
            assert!(!item["label"].as_str().unwrap().is_empty());
            assert!(!item["detail"].as_str().unwrap().is_empty());
        }
    }
    let checked = cli(&data)
        .args(["connect", "--client", "codex", "--check"])
        .output()
        .await
        .unwrap();
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
    let saved: serde_json::Value = serde_json::from_slice(
        &std::fs::read(home.join(".gemini/config/plugins/pivor/mcp_config.json")).unwrap(),
    )
    .unwrap();
    let pivor = &saved["mcpServers"]["mcp"];
    let mut bridge = Command::new(pivor["command"].as_str().unwrap())
        .env_remove("PIVOR_PARENT_TASK_ID")
        .args(
            pivor["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|arg| arg.as_str().unwrap()),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mcp = tokio::time::timeout(
        Duration::from_secs(5),
        ().serve((bridge.stdout.take().unwrap(), bridge.stdin.take().unwrap())),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(tools_match_contract(
        &mcp.list_tools(Default::default()).await.unwrap().tools
    ));
    let history = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let history = client.connection_history().await.unwrap();
            if !history.is_empty() {
                break history;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].event.client_id, Some(CliId::Antigravity));
    assert_eq!(history[0].event.transport, "stdio");
    let antigravity = client
        .connections()
        .await
        .unwrap()
        .into_iter()
        .find(|client| client.id == CliId::Antigravity)
        .unwrap();
    assert!(antigravity.diagnostics.connection.is_some());
    let checked = client
        .check_mcp(&DiagnoseMcpRequest {
            target_cli_id: antigravity.id,
            expected_revision: antigravity.revision,
        })
        .await
        .unwrap();
    assert_eq!(
        checked.diagnostics.connection.unwrap().connected_at,
        history[0].connected_at
    );
    mcp.cancel().await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), bridge.wait())
        .await
        .unwrap()
        .unwrap();
    let clients = client.connections().await.unwrap();
    let codex = clients.iter().find(|item| item.id == CliId::Codex).unwrap();
    std::fs::write(&codex.config_path, "model = \"changed\"\n").unwrap();
    let error = client
        .install_mcp(&InstallMcpRequest {
            target_cli_id: CliId::Codex,
            expected_revision: codex.revision.clone(),
            replace: true,
            confirm_target: false,
        })
        .await
        .unwrap_err();
    assert_eq!(error.code, "config_changed");
    let error = client
        .check_mcp(&DiagnoseMcpRequest {
            target_cli_id: CliId::Codex,
            expected_revision: codex.revision.clone(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.code, "config_changed");
    let noninteractive = cli(&data)
        .arg("connect")
        .stdin(Stdio::null())
        .output()
        .await
        .unwrap();
    assert!(!noninteractive.status.success());
    client.shutdown().await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), server.wait())
        .await
        .unwrap()
        .unwrap();
}
