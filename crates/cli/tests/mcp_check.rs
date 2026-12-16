#![cfg(unix)]

use pivor_client::ServiceClient;
use pivor_core::{CliId, PermissionMode, PermissionSource, Settings, TaskState};
use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Stdio, time::Duration};
use tokio::{
    process::Command,
    time::{sleep, timeout},
};

fn cli(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_pivor"));
    command
        .arg("--data-dir")
        .arg(root.join("data"))
        .env("HOME", root)
        .env("CODEX_HOME", root.join("codex-home"))
        .env("PIVOR_CLIENT_HOME", root)
        .env("SHELL", "/bin/sh")
        .env_remove("PIVOR_PARENT_TASK_ID")
        .env_remove("PIVOR_MCP_DIAGNOSTIC")
        .kill_on_drop(true);
    command
}

fn git(repository: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .current_dir(repository)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", repository.parent().unwrap())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[tokio::test]
async fn mcp_check_uses_read_only_and_validates_the_marker_without_recording_a_connection() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let data = root.join("data");
    let workspace = root.join("workspace");
    fs::create_dir(&workspace).unwrap();
    git(&workspace, &["init", "-q"]);
    git(
        &workspace,
        &[
            "-c",
            "user.email=pivor@example.test",
            "-c",
            "user.name=Pivor",
            "commit",
            "--allow-empty",
            "-qm",
            "fixture",
        ],
    );
    let fixture = root.join("codex");
    fs::write(
        &fixture,
        r#"#!/bin/sh
if [ "$1" = --version ]; then
    printf '%s\n' 'codex 1.0.0'
    exit 0
fi
case " $* " in
    *' -s read-only '*) ;;
    *) exit 42 ;;
esac
printf '%s\n' '{"type":"thread.started","thread_id":"mcp-check-fixture"}'
/bin/cat "$(dirname "$0")/reply.json"
printf '%s\n' '{"type":"turn.completed"}'
"#,
    )
    .unwrap();
    fs::set_permissions(&fixture, fs::Permissions::from_mode(0o700)).unwrap();

    let mut server = cli(&root)
        .arg("serve")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let client = timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(client) = ServiceClient::discover(&data).await {
                return client;
            }
            if let Some(status) = server.try_wait().unwrap() {
                panic!("isolated service exited during startup: {status}");
            }
            sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("isolated service did not start");
    let mut settings = Settings {
        default_worktree: true,
        ..Default::default()
    };
    for cli in &mut settings.clis {
        cli.enabled = cli.id == CliId::Codex;
        cli.executable = fixture.to_str().unwrap().into();
        if cli.id == CliId::Codex {
            cli.permission = PermissionMode::AllowEdits;
        }
    }
    settings.agents.push(
        serde_json::from_value(json!({
            "id":"agt_check", "name":"Reviewer", "cli_id":"codex", "enabled":true,
            "permission":"read_only", "instructions":"Only inspect"
        }))
        .unwrap(),
    );
    client.save_settings(&settings).await.unwrap();

    let listed = cli(&root).arg("agents").output().await.unwrap();
    assert!(listed.status.success());
    let agents: Vec<pivor_core::AgentStatus> = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].agent_id.0, "agt_check");
    assert!(agents[0].has_instructions);
    assert!(!String::from_utf8_lossy(&listed.stdout).contains("Only inspect"));

    let protocol = cli(&root).arg("mcp-check").output().await.unwrap();
    assert!(
        protocol.status.success(),
        "{}",
        String::from_utf8_lossy(&protocol.stderr)
    );
    assert!(client.tasks().await.unwrap().is_empty());
    assert!(client.connection_history().await.unwrap().is_empty());

    for (reply, succeeds) in [
        (" \nPIVOR_READY\t ", true),
        ("PIVOR_READY plus extra text", false),
    ] {
        fs::write(
            root.join("reply.json"),
            format!(
                "{}\n",
                json!({
                    "type": "item.completed",
                    "item": {"type": "agent_message", "text": reply},
                })
            ),
        )
        .unwrap();
        let checked = cli(&root)
            .arg("mcp-check")
            .arg("--cwd")
            .arg(&workspace)
            .output()
            .await
            .unwrap();
        let stderr = String::from_utf8_lossy(&checked.stderr);
        assert_eq!(checked.status.success(), succeeds, "{stderr}");
        assert!(
            stderr.contains("The MCP test task returned an answer"),
            "{stderr}"
        );
        let expected = if succeeds {
            "MCP test marker verified"
        } else {
            "did not return exactly PIVOR_READY"
        };
        assert!(stderr.contains(expected), "{stderr}");
    }

    let tasks = client.tasks().await.unwrap();
    assert_eq!(tasks.len(), 2);
    for task in tasks {
        assert_eq!(task.state, TaskState::Succeeded);
        assert_eq!(task.permission, Some(PermissionMode::ReadOnly));
        let permission = task.permission_context.unwrap();
        assert_eq!(permission.configured, PermissionMode::AllowEdits);
        assert_eq!(permission.source, PermissionSource::Request);
        assert!(task.worktree_path.is_none());
        assert_eq!(
            task.execution_cwd.as_deref().map(Path::new),
            Some(workspace.as_path())
        );
    }
    assert_eq!(git(&workspace, &["worktree", "list"]).lines().count(), 1);
    assert!(client.connection_history().await.unwrap().is_empty());
    let dispatch = async |command: &str, request: serde_json::Value| {
        let file = root.join("request.json");
        fs::write(&file, serde_json::to_vec(&request).unwrap()).unwrap();
        let output = cli(&root).arg(command).arg(file).output().await.unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let receipt: pivor_core::TaskRecord = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(receipt.agent_id.as_ref(), Some(&agents[0].agent_id));
        let task = client
            .wait(&pivor_core::WaitTaskRequest {
                task_id: receipt.id,
                timeout_secs: Some(5),
            })
            .await
            .unwrap();
        assert_eq!(task.state, TaskState::Succeeded);
        task
    };
    let source = dispatch(
        "start",
        json!({"agent_id":"agt_check","cwd":workspace,"prompt":"Review"}),
    )
    .await;
    let target = dispatch(
        "handoff",
        json!({"agent_id":"agt_check","source_task_id":source.id,"prompt":"Check"}),
    )
    .await;
    assert_eq!(target.handoff.unwrap().source_agent_id, source.agent_id);
    let output = cli(&root)
        .args(["sessions", "--agent", "agt_check", "--cli", "codex"])
        .output()
        .await
        .unwrap();
    assert!(output.status.success());
    let sessions: pivor_core::SessionList = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(sessions.sessions.len(), 2);
    client.shutdown().await.unwrap();
    assert!(
        timeout(Duration::from_secs(5), server.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
}
