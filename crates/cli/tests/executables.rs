#![cfg(unix)]

use pivor_client::ServiceClient;
use pivor_core::*;
use std::{os::unix::fs::PermissionsExt, path::Path, process::Stdio, time::Duration};
use tokio::process::Command;

fn executable(path: &Path, content: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[tokio::test]
async fn shell_path_discovery_detaches_from_the_service_controlling_terminal() {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let data = root.join("data");
    let shell = root.join("sh");
    executable(
        &shell,
        br##"#!/bin/sh
if ( : < /dev/tty ) 2>/dev/null; then
    exit 1
fi
PATH="$PIVOR_DISCOVERY_TEST_ROOT/bin"
export PATH
exec /bin/sh -c "$4"
"##,
    );
    let codex = root.join("bin/codex");
    executable(&codex, b"#!/bin/sh\nexit 0\n");
    let mut master = -1;
    let mut slave = -1;
    assert_eq!(
        unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        },
        0
    );
    let _master = unsafe { OwnedFd::from_raw_fd(master) };
    let slave = unsafe { OwnedFd::from_raw_fd(slave) };
    for fd in [master, slave.as_raw_fd()] {
        assert_ne!(
            unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) },
            -1
        );
    }
    let slave_fd = slave.as_raw_fd();
    let mut command = Command::new(env!("CARGO_BIN_EXE_pivor"));
    command
        .arg("--data-dir")
        .arg(&data)
        .arg("serve")
        .env("PATH", "/usr/bin:/bin")
        .env("SHELL", &shell)
        .env("PIVOR_DISCOVERY_TEST_ROOT", &root)
        .env("PIVOR_CLIENT_HOME", root.join("clients"))
        .stdin(Stdio::from(slave.try_clone().unwrap()))
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .kill_on_drop(true);
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() == -1 || libc::ioctl(slave_fd, libc::TIOCSCTTY as _, 0) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut server = command.spawn().unwrap();
    drop(slave);
    let client = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(client) = ServiceClient::discover(&data).await {
                break client;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let mut settings = Settings::default();
    for cli in &mut settings.clis {
        cli.enabled = false;
        if cli.id != CliId::Codex {
            cli.executable = root.join("missing").to_string_lossy().into_owned();
        }
    }
    client.save_settings(&settings).await.unwrap();
    let clients = client.connections().await;
    client.shutdown().await.unwrap();
    assert!(server.wait().await.unwrap().success());
    assert_eq!(
        clients
            .unwrap()
            .iter()
            .find(|client| client.id == CliId::Codex)
            .unwrap()
            .executable
            .as_deref()
            .map(Path::new),
        Some(codex.as_path())
    );
}

#[tokio::test]
async fn scanning_and_tasks_follow_installation_changes_with_a_sparse_service_path() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let data = root.join("data");
    let workspace = root.join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    let shell = root.join("sh");
    executable(
        &shell,
        br##"#!/bin/sh
PATH="$(/bin/cat "$PIVOR_DISCOVERY_TEST_ROOT/selected-path")"
export PATH
printf x >> "$PIVOR_DISCOVERY_TEST_ROOT/shell-count"
printf 'shell startup output\n'
exec /bin/sh -c "$4"
"##,
    );
    let installations = [
        root.join("custom install one/bin"),
        root.join("custom install two/bin"),
    ];
    for bin in &installations {
        executable(
            &bin.join("codex"),
            b"#!/usr/bin/env pivor-discovery-runtime\n",
        );
        executable(&bin.join("pivor-discovery-runtime"), br##"#!/bin/sh
if [ "$2" = --version ]; then printf 'codex-cli 1.0.0\n'; exit 0; fi
printf '%s' "$PATH" > runtime-path.txt
printf '%s\n' '{"type":"thread.started","thread_id":"discovery-fixture"}' '{"type":"item.completed","item":{"type":"agent_message","text":"discovery ready"}}' '{"type":"turn.completed"}'
"##);
    }
    std::fs::write(
        root.join("selected-path"),
        installations[0].to_str().unwrap(),
    )
    .unwrap();
    let mut server = Command::new(env!("CARGO_BIN_EXE_pivor"))
        .arg("--data-dir")
        .arg(&data)
        .arg("serve")
        .env("PATH", "/usr/bin:/bin")
        .env("SHELL", &shell)
        .env("PIVOR_DISCOVERY_TEST_ROOT", &root)
        .env("PIVOR_CLIENT_HOME", root.join("clients"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let client = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(client) = ServiceClient::discover(&data).await {
                break client;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let mut settings = Settings {
        workspaces: vec![workspace.to_string_lossy().into_owned()],
        ..Default::default()
    };
    for cli in &mut settings.clis {
        cli.enabled = cli.id == CliId::Codex;
        cli.executable = if cli.id == CliId::Codex {
            "codex".into()
        } else {
            root.join("missing")
                .join(cli.id.executable())
                .to_string_lossy()
                .into_owned()
        };
    }
    settings = client.save_settings(&settings).await.unwrap();
    for bin in &installations {
        std::fs::write(root.join("selected-path"), bin.to_str().unwrap()).unwrap();
        let scan = Command::new(env!("CARGO_BIN_EXE_pivor"))
            .arg("--data-dir")
            .arg(&data)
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
        let scanned = clients
            .iter()
            .find(|client| client.id == CliId::Codex)
            .unwrap();
        assert_eq!(
            scanned.executable.as_deref().map(Path::new),
            Some(bin.join("codex").as_path())
        );
        let clis = client.clis().await.unwrap();
        let cli = clis
            .iter()
            .find(|cli| cli.config.id == CliId::Codex)
            .unwrap();
        assert_eq!(cli.resolved_path, scanned.executable);
        let started = client
            .start(&StartTaskRequest {
                cli_id: Some(CliId::Codex),
                agent_id: None,
                cwd: workspace.to_string_lossy().into_owned(),
                worktree: None,
                prompt: "fixture".into(),
                files: None,
                output_schema: None,
                model: None,
                reasoning_effort: None,
                permission: None,
                caller: None,
                timeout_secs: Some(5),
                idempotency_key: None,
            })
            .await
            .unwrap();
        let result = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let result = client
                    .wait(&WaitTaskRequest {
                        task_id: started.id.clone(),
                        timeout_secs: Some(1),
                    })
                    .await
                    .unwrap();
                if result.state.is_terminal() {
                    break result;
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(result.state, TaskState::Succeeded, "{result:?}");
        assert_eq!(result.output, "discovery ready");
        let runtime_path = std::fs::read_to_string(workspace.join("runtime-path.txt")).unwrap();
        assert_eq!(
            std::env::split_paths(&runtime_path).next().as_deref(),
            Some(bin.as_path())
        );
    }
    executable(
        &installations[0].join("codex"),
        b"#!/bin/sh\nprintf 'required helper not found\\n' >&2\nexit 127\n",
    );
    std::fs::write(
        root.join("selected-path"),
        std::env::join_paths(&installations)
            .unwrap()
            .as_encoded_bytes(),
    )
    .unwrap();
    let working = installations[1].join("codex");
    let listed = client
        .discover_executables(&DiscoverExecutablesRequest {
            cli_id: CliId::Codex,
            executable: working.to_string_lossy().into_owned(),
            mode: ExecutableDiscoveryMode::List,
        })
        .await
        .unwrap();
    assert_eq!(listed.resolved_path.as_deref(), working.to_str());
    assert_eq!(
        listed.preferred_path.as_deref(),
        installations[0].join("codex").to_str()
    );
    assert!(
        listed
            .candidates
            .iter()
            .all(|candidate| candidate.startup_checking)
    );
    let shell_count = std::fs::read(root.join("shell-count")).unwrap();
    for path in [&working, &root.join("missing")] {
        let result = client
            .discover_executables(&DiscoverExecutablesRequest {
                cli_id: CliId::Codex,
                executable: path.to_string_lossy().into_owned(),
                mode: ExecutableDiscoveryMode::Check,
            })
            .await
            .unwrap();
        if path == &working {
            assert_eq!(result.candidates.len(), 1);
            assert_eq!(result.candidates[0].version.as_deref(), Some("1.0.0"));
            assert!(!result.candidates[0].startup_checking);
        } else {
            assert!(result.resolved_path.is_none());
            assert!(result.candidates.is_empty());
        }
    }
    assert_eq!(
        std::fs::read(root.join("shell-count")).unwrap(),
        shell_count
    );
    let discovered = client
        .discover_executables(&DiscoverExecutablesRequest {
            cli_id: CliId::Codex,
            executable: "codex".into(),
            mode: ExecutableDiscoveryMode::Full,
        })
        .await
        .unwrap();
    assert_eq!(
        discovered.resolved_path.as_deref().map(Path::new),
        Some(installations[0].join("codex").as_path())
    );
    assert!(!discovered.candidates[0].startup_verified);
    assert!(
        discovered.candidates[0]
            .detail
            .contains("required helper not found")
    );
    assert!(
        discovered
            .candidates
            .iter()
            .any(|candidate| Path::new(&candidate.path) == working && candidate.startup_verified)
    );
    assert_eq!(
        client.clis().await.unwrap()[0].resolved_path,
        discovered.resolved_path
    );
    let request = StartTaskRequest {
        cli_id: Some(CliId::Codex),
        agent_id: None,
        cwd: workspace.to_string_lossy().into_owned(),
        worktree: None,
        prompt: "fixture".into(),
        files: None,
        output_schema: None,
        model: None,
        reasoning_effort: None,
        permission: None,
        caller: None,
        timeout_secs: Some(5),
        idempotency_key: None,
    };
    assert_eq!(
        client.start(&request).await.unwrap_err().code,
        "cli_startup_failed"
    );
    settings.clis[0].executable = working.to_string_lossy().into_owned();
    settings = client.save_settings(&settings).await.unwrap();
    assert!(client.clis().await.unwrap()[0].available);
    let chosen = client.start(&request).await.unwrap();
    assert_eq!(
        client
            .wait(&WaitTaskRequest {
                task_id: chosen.id,
                timeout_secs: Some(5)
            })
            .await
            .unwrap()
            .state,
        TaskState::Succeeded
    );
    assert_eq!(
        client
            .discover_executables(&DiscoverExecutablesRequest {
                cli_id: CliId::Codex,
                executable: String::new(),
                mode: ExecutableDiscoveryMode::Full,
            })
            .await
            .unwrap_err()
            .code,
        "invalid_request"
    );

    settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Codex)
        .unwrap()
        .executable = root.join("removed/codex").to_string_lossy().into_owned();
    client.save_settings(&settings).await.unwrap();
    let clients = client.connections().await.unwrap();
    assert!(
        clients
            .iter()
            .find(|client| client.id == CliId::Codex)
            .unwrap()
            .executable
            .is_none()
    );
    assert!(
        !client
            .clis()
            .await
            .unwrap()
            .iter()
            .find(|cli| cli.config.id == CliId::Codex)
            .unwrap()
            .available
    );
    client.shutdown().await.unwrap();
    assert!(server.wait().await.unwrap().success());
}
