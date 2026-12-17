#![cfg(unix)]

use pivor_client::ServiceClient;
use pivor_core::*;
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Output, Stdio},
    time::{Duration, SystemTime},
};
use tokio::process::{Child, Command};

struct Fixture {
    _directory: tempfile::TempDir,
    root: PathBuf,
    server: Child,
    client: ServiceClient,
}

fn script(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

impl Fixture {
    async fn start(variables: &[(&str, &str)]) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        let data = root.join("data");
        fs::create_dir(root.join("work")).unwrap();
        script(
            &root.join("sh"),
            r#"
export PATH="$HOME/bin:/bin:/usr/bin"
if test -f "$HOME/shell"; then . "$HOME/shell"; fi
for arg do script=$arg; done
exec /bin/sh -c "$script"
"#,
        );
        script(
            &root.join("bin/codex"),
            r#"
if [ "$1" = --version ]; then echo 'codex-cli 1.2.3-beta.4'; exit 0; fi
printf '%s' "${CODEX_HOME-unset}" > seen
printf '%s\n' '{"type":"thread.started","thread_id":"fixture"}' '{"type":"item.completed","item":{"type":"agent_message","text":"ok"}}' '{"type":"turn.completed"}'
"#,
        );
        let mut command = Command::new(env!("CARGO_BIN_EXE_pivor"));
        command
            .env_clear()
            .env("HOME", &root)
            .env("SHELL", root.join("sh"))
            .env("PATH", "/bin:/usr/bin")
            .current_dir(&root);
        for (name, value) in variables {
            command.env(name, value.replace("$HOME", root.to_str().unwrap()));
        }
        let server = command
            .arg("--data-dir")
            .arg(&data)
            .arg("serve")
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
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap();
        let mut settings = Settings::default();
        for cli in &mut settings.clis {
            cli.enabled = cli.id == CliId::Codex;
            if !cli.enabled {
                cli.executable = root
                    .join("bin")
                    .join(cli.id.executable())
                    .to_str()
                    .unwrap()
                    .to_owned();
            }
        }
        client.save_settings(&settings).await.unwrap();
        Self {
            _directory: directory,
            root,
            server,
            client,
        }
    }

    async fn scan(&self, id: CliId) -> McpClientStatus {
        self.client
            .connections()
            .await
            .unwrap()
            .into_iter()
            .find(|item| item.id == id)
            .unwrap()
    }

    async fn connect(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_pivor"))
            .env_clear()
            .env("HOME", &self.root)
            .arg("--data-dir")
            .arg(self.root.join("data"))
            .arg("connect")
            .args(args)
            .output()
            .await
            .unwrap()
    }

    fn task(&self, id: CliId) -> StartTaskRequest {
        StartTaskRequest {
            cli_id: Some(id),
            agent_id: None,
            cwd: self.root.join("work").to_str().unwrap().into(),
            worktree: None,
            prompt: "fixture".into(),
            files: None,
            output_schema: None,
            model: None,
            reasoning_effort: None,
            permission: None,
            caller: None,
            timeout_secs: Some(8),
            idempotency_key: None,
        }
    }

    async fn wait(&self, id: String) {
        let result = self
            .client
            .wait(&WaitTaskRequest {
                task_id: id,
                timeout_secs: Some(10),
            })
            .await
            .unwrap();
        assert_eq!(result.state, TaskState::Succeeded, "{result:?}");
    }

    async fn stop(mut self) {
        self.client.shutdown().await.unwrap();
        assert!(self.server.wait().await.unwrap().success());
    }
}

#[tokio::test]
async fn cli_handoff_uses_the_sources_workspace_and_a_separate_session() {
    let fixture = Fixture::start(&[]).await;
    script(
        &fixture.root.join("bin/claude"),
        r#"
if [ "$1" = --version ]; then echo 'Claude Code 1.0'; exit 0; fi
printf '%s\n' "$@" > handoff-args
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"review","result":"reviewed"}'
"#,
    );
    let mut settings = fixture.client.settings().await.unwrap();
    let target = settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Claude)
        .unwrap();
    target.enabled = true;
    target.permission = PermissionMode::AllowEdits;
    fixture.client.save_settings(&settings).await.unwrap();
    let source = fixture
        .client
        .start(&fixture.task(CliId::Codex))
        .await
        .unwrap();
    fixture.wait(source.id.clone()).await;
    let file = fixture.root.join("handoff.json");
    let request = serde_json::json!({"source_task_id":source.id, "cli_id":"claude", "prompt":"Review independently"});
    fs::write(&file, request.to_string()).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_pivor"))
        .env_clear()
        .env("HOME", &fixture.root)
        .arg("--data-dir")
        .arg(fixture.root.join("data"))
        .arg("handoff")
        .arg(&file)
        .output()
        .await
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let review: TaskRecord = serde_json::from_slice(&result.stdout).unwrap();
    assert_ne!(review.session_id, source.session_id);
    assert_eq!(review.handoff.unwrap().source_task_id, source.id);
    fixture.wait(review.id).await;
    let args = fs::read_to_string(fixture.root.join("work/handoff-args")).unwrap();
    assert!(args.contains("--permission-mode\nplan\n"));
    assert!(!args.contains("--resume"));
    assert!(args.ends_with("Review independently\n"));
    fixture.stop().await;
}

#[tokio::test]
async fn execution_and_installation_respect_their_own_directory_sources() {
    for (env, shell, source, target) in [
        (None, false, "default", ".codex"),
        (None, true, "login_shell", ".codex"),
        (Some("$HOME/service"), true, "service_env", "service"),
    ] {
        let variables = env
            .map(|v| ("CODEX_HOME", v))
            .into_iter()
            .collect::<Vec<_>>();
        let fixture = Fixture::start(&variables).await;
        let root = &fixture.root;
        if shell {
            fs::write(root.join("shell"), "export CODEX_HOME=$HOME/shell-home\n").unwrap();
        }
        let status = fixture.scan(CliId::Codex).await;
        let execution = root.join(if source == "login_shell" {
            "shell-home"
        } else {
            target
        });
        let config = root.join(target).join("config.toml");
        assert_eq!(Path::new(&status.config_path), config);
        let task = fixture
            .client
            .start(&fixture.task(CliId::Codex))
            .await
            .unwrap();
        fixture.wait(task.id).await;
        assert_eq!(
            fs::read_to_string(root.join("work/seen")).unwrap(),
            if source == "default" {
                "unset"
            } else {
                execution.to_str().unwrap()
            }
        );
        let locations = &serde_json::to_value(&status).unwrap()["locations"];
        assert_eq!(locations["execution_source"], source);
        assert_eq!(locations["execution_root"], execution.to_str().unwrap());
        assert_eq!(
            locations["target_source"],
            if env.is_some() {
                "service_env"
            } else {
                "default"
            }
        );
        let mut args = vec!["--client", "codex"];
        if source == "login_shell" {
            assert_eq!(locations["review_reason"], "different_roots");
            let failed = fixture.connect(&args).await;
            assert!(!failed.status.success() && failed.stdout.is_empty());
            assert!(String::from_utf8_lossy(&failed.stderr).contains("--confirm-config"));
            assert!(!root.join(target).exists());
            args.extend(["--confirm-config", status.config_path.as_str()]);
        } else {
            assert!(locations["review_reason"].is_null());
        }
        for changed in [true, false] {
            let output = fixture.connect(&args).await;
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let result: InstallMcpResult = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(result.changed, changed);
            assert!(result.backup_path.is_none());
            assert_eq!(result.client.state, "installed");
        }
        assert!(config.is_file() && root.join(target).join("skills/pivor/SKILL.md").is_file());
        assert!(!root.join("shell-home").exists());
        fixture.stop().await;
    }
}

fn install_request(status: &McpClientStatus) -> InstallMcpRequest {
    InstallMcpRequest {
        target_cli_id: status.id,
        expected_revision: status.revision.clone(),
        replace: false,
        confirm_target: false,
    }
}

#[tokio::test]
async fn confirmation_is_bound_to_the_scan_and_independent_of_conflict_replacement() {
    let f = Fixture::start(&[]).await;
    let shell = f.root.join("shell");
    fs::write(&shell, "export CODEX_HOME=$HOME/a").unwrap();
    let first = f.scan(CliId::Codex).await;
    let mut old = install_request(&first);
    assert_eq!(
        f.client.install_mcp(&old).await.unwrap_err().code,
        "mcp_target_confirmation_required"
    );
    fs::write(&shell, "export CODEX_HOME=$HOME/b").unwrap();
    let second = f.scan(CliId::Codex).await;
    assert_ne!(first.revision, second.revision);
    assert_eq!(second.revision, f.scan(CliId::Codex).await.revision);
    old.confirm_target = true;
    assert_eq!(
        f.client.install_mcp(&old).await.unwrap_err().code,
        "config_changed"
    );
    let target = f.root.join(".codex");
    assert!(!target.exists());
    let path = target.join("config.toml");
    fs::create_dir(&target).unwrap();
    let conflict = "[mcp_servers.pivor]\ncommand = \"other\"\n";
    fs::write(&path, conflict).unwrap();
    let current = f.scan(CliId::Codex).await;
    assert_eq!(current.state, "conflict");
    for (confirm_target, replace, code) in [
        (false, true, "mcp_target_confirmation_required"),
        (true, false, "mcp_conflict"),
    ] {
        let error = f
            .client
            .install_mcp(&InstallMcpRequest {
                confirm_target,
                replace,
                ..install_request(&current)
            })
            .await
            .unwrap_err();
        assert_eq!(error.code, code);
    }
    for wrong in [
        "config.toml",
        "/wrong",
        &format!("{}/./config.toml", target.display()),
    ] {
        let output = f
            .connect(&["--client", "codex", "--replace", "--confirm-config", wrong])
            .await;
        assert!(!output.status.success() && output.stdout.is_empty());
    }
    assert_eq!(fs::read_dir(&target).unwrap().count(), 1);
    assert_eq!(fs::read_to_string(&path).unwrap(), conflict);
    let output = f
        .connect(&[
            "--client",
            "codex",
            "--replace",
            "--confirm-config",
            &current.config_path,
        ])
        .await;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let installed: InstallMcpResult = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        fs::read_to_string(installed.backup_path.unwrap()).unwrap(),
        conflict
    );
    assert_eq!(fs::read_dir(&target).unwrap().count(), 3);
    assert_eq!(
        f.client
            .install_mcp(&install_request(&installed.client))
            .await
            .unwrap_err()
            .code,
        "mcp_target_confirmation_required"
    );
    let checked = f.connect(&["--client", "codex", "--check"]).await;
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
    let status: McpClientStatus = serde_json::from_slice(&checked.stdout).unwrap();
    assert_eq!(
        status.locations.unwrap().review_reason,
        Some(TargetReviewReason::DifferentRoots)
    );
    assert!(status.diagnostics.protocol.unwrap().passed);
    assert!(
        !serde_json::to_string(&f.client.clis().await.unwrap())
            .unwrap()
            .contains("execution_root")
    );
    assert!(
        !fs::read_to_string(f.root.join("data/pivor.log"))
            .unwrap()
            .contains(f.root.join("b").to_str().unwrap())
    );
    f.stop().await;
}

#[tokio::test]
async fn unsafe_targets_cannot_be_confirmed_and_native_configs_remain_manageable() {
    let f = Fixture::start(&[
        ("CODEX_HOME", ""),
        ("DSH_HOME", "~/relative"),
        ("HERMES_HOME", ""),
        ("CLAUDE_CONFIG_DIR", "$HOME/claude-work"),
    ])
    .await;
    fs::write(f.root.join(".claude.json"), "{}").unwrap();
    let clients = f.client.connections().await.unwrap();
    let status = |id| clients.iter().find(|item| item.id == id).unwrap();
    for id in [CliId::Codex, CliId::Deepseek] {
        let client = status(id);
        assert_eq!(client.state, "invalid");
        assert!(client.config_path.is_empty());
        assert_eq!(
            client.locations.as_ref().unwrap().target_source,
            LocationSource::Invalid
        );
        let error = f
            .client
            .install_mcp(&InstallMcpRequest {
                replace: true,
                confirm_target: true,
                ..install_request(client)
            })
            .await
            .unwrap_err();
        assert_eq!(error.code, "invalid_config");
        let error = f
            .client
            .check_mcp(&DiagnoseMcpRequest {
                target_cli_id: id,
                expected_revision: client.revision.clone(),
            })
            .await
            .unwrap_err();
        assert_eq!(error.code, "invalid_config");
    }
    assert!(!f.root.join("~").exists() && !f.root.join("config.toml").exists());
    assert_eq!(
        status(CliId::Hermes)
            .locations
            .as_ref()
            .unwrap()
            .target_source,
        LocationSource::Default
    );
    let claude = status(CliId::Claude);
    assert!(claude.detected && claude.executable.is_none());
    assert_eq!(
        claude.locations.as_ref().unwrap().review_reason,
        Some(TargetReviewReason::CustomUnverified)
    );
    assert_eq!(
        f.client
            .install_mcp(&install_request(claude))
            .await
            .unwrap_err()
            .code,
        "mcp_target_confirmation_required"
    );
    assert!(
        f.client
            .install_mcp(&InstallMcpRequest {
                confirm_target: true,
                ..install_request(claude)
            })
            .await
            .unwrap()
            .changed
    );
    assert!(!f.root.join("claude-work").exists());
    assert!(f.root.join(".claude/skills/pivor/SKILL.md").is_file());
    assert_eq!(
        f.client
            .install_mcp(&install_request(status(CliId::Zcode)))
            .await
            .unwrap_err()
            .code,
        "client_not_found"
    );
    let mut legacy = serde_json::to_value(claude).unwrap();
    legacy.as_object_mut().unwrap().remove("locations");
    assert!(
        serde_json::from_value::<McpClientStatus>(legacy)
            .unwrap()
            .locations
            .is_none()
    );
    let old: InstallMcpRequest =
        serde_json::from_str(r#"{"target_cli_id":"codex","expected_revision":"old"}"#).unwrap();
    assert!(!old.confirm_target);
    f.stop().await;
}

#[tokio::test]
async fn isolated_manifest_rejects_redirected_directories_and_hides_external_profiles() {
    let f = Fixture::start(&[
        ("PIVOR_CLIENT_HOME", "$HOME/clients"),
        ("CODEX_HOME", "$HOME/external"),
        ("HERMES_HOME", "$HOME/external"),
        ("CLAUDE_CONFIG_DIR", "$HOME/external"),
    ])
    .await;
    let home = f.root.join("clients");
    let external = f.root.join("external");
    fs::create_dir(&home).unwrap();
    fs::create_dir(&external).unwrap();
    fs::write(f.root.join("shell"), "export DSH_HOME=$HOME/external").unwrap();
    fs::write(external.join("config.toml"), "external control").unwrap();
    for id in CliId::ALL {
        script(&f.root.join("bin").join(id.executable()), "echo fixture");
    }
    let clients = f.client.connections().await.unwrap();
    assert!(
        !serde_json::to_string(&clients)
            .unwrap()
            .contains(external.to_str().unwrap())
    );
    for item in &clients {
        let locations = item.locations.as_ref().unwrap();
        assert_eq!(locations.target_source, LocationSource::Isolated);
        assert!(locations.review_reason.is_none());
        assert!(
            item.items
                .iter()
                .filter_map(|item| item.path.as_ref())
                .all(|path| Path::new(path).starts_with(&home))
        );
        assert!(
            f.client
                .install_mcp(&install_request(item))
                .await
                .unwrap()
                .changed
        );
    }
    fs::rename(home.join(".codex"), home.join("original")).unwrap();
    std::os::unix::fs::symlink(&external, home.join(".codex")).unwrap();
    let blocked = f.scan(CliId::Codex).await;
    assert_eq!(blocked.state, "invalid");
    assert!(blocked.config_path.is_empty());
    assert!(
        f.client
            .install_mcp(&install_request(&blocked))
            .await
            .is_err()
    );
    assert_eq!(fs::read_dir(&external).unwrap().count(), 1);
    assert_eq!(
        fs::read_to_string(external.join("config.toml")).unwrap(),
        "external control"
    );
    f.stop().await;
}

#[tokio::test]
async fn hermes_uses_the_managed_profile_and_deepseek_isolates_model_discovery() {
    for named in [false, true] {
        let variables = named
            .then_some(("HERMES_HOME", "$HOME/profiles/work"))
            .into_iter()
            .collect::<Vec<_>>();
        let f = Fixture::start(&variables).await;
        let home = &f.root;
        fs::write(
            home.join("shell"),
            "export HERMES_HOME=$HOME/ignored DSH_HOME=$HOME/dsh-work",
        )
        .unwrap();
        script(
            &home.join("bin/hermes"),
            r#"
printf '%s\n' "$HERMES_HOME" >> "$HOME/hermes-roots"
case "$1" in
  --version) echo 'Hermes v0.23.6' ;;
  --help) echo 'Reasoning effort for this invocation: low, high.' ;;
  *) echo "$@" > "$HOME/hermes-args"
     echo '{"type":"result","session_id":"h1","text":"ok","exit_code":0}' ;;
esac
"#,
        );
        script(
            &home.join("bin/dsh"),
            r#"
printf '%s %s\n' "$DSH_HOME" "$2" >> "$HOME/dsh-roots"
if [ "$1" = --version ]; then echo 'dsh 1.0.0'; exit; fi
if [ "$DSH_HOME" != "$HOME/dsh-work" ]; then
  profile="$DSH_HOME/profiles/$2"
  mkdir -p "$profile"
  printf 'generated' > "$profile/cordis.yml"
  if [ "$2" = web ]; then
    [ -f "$profile/package.json" ] && [ -f "$profile/compatibility.json" ] || exit 10
    [ ! -e "$DSH_HOME/.credentials.yaml" ] && [ ! -e "$DSH_HOME/.env" ] || exit 11
    [ "$(cat "$DSH_HOME/cordis.patch.yml")" = 'home patch' ] || exit 12
    [ "$(cat "$profile/cordis.patch.yml")" = 'web patch' ] || exit 13
  fi
fi
if [ "$3" = --dump-config ]; then
  cat <<'YAML'
- id: agent-default-model
  name: model
  config: {provider: fixture, model: selected}
YAML
  for entry in llm-deepseek llm-deepseek-account llm-pi-ai authorization deepseek-account; do
    printf '%s\n' "- id: $entry" "  name: fixture-$entry"
  done
  printf '%s\n' '- id: credentials' "  name: '@deepseek-ai/dsh-credentials-local'"
  if [ "$2" = acp ]; then
    cat <<'YAML'
- id: acp
  name: '@deepseek-ai/dsh-acp'
  config: {provider: fixture, model: selected}
- id: session-persistence-jsonl
  name: '@deepseek-ai/dsh-session-persistence-jsonl'
  config: {root: native-sessions}
- id: storage-json
  name: '@deepseek-ai/dsh-storage-json'
  config: {root: native-storages}
- id: session-query-sqlite
  name: '@deepseek-ai/dsh-session-query-sqlite'
- id: session-title-llm
  name: '@deepseek-ai/dsh-session-title-llm'
YAML
  fi
  exit
fi
if [ "$2" = acp ]; then
  [ "$3" = --patch ] && [ -f "$4" ] || exit 1
  [ -L "$DSH_HOME/.credentials.yaml" ] && [ "$(cat "$DSH_HOME/.credentials.yaml")" = 'fixture token' ] || exit 14
  [ -L "$DSH_HOME/.env" ] && [ "$(cat "$DSH_HOME/.env")" = 'DSH_TEST=1' ] || exit 15
  printf 'atomic replacement' > "$DSH_HOME/.credentials.yaml.tmp"
  mv -f "$DSH_HOME/.credentials.yaml.tmp" "$DSH_HOME/.credentials.yaml"
  while IFS= read -r request; do
    id=$(printf '%s\n' "$request" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
    [ -n "$id" ] || exit 1
    case "$request" in
      *'"method":"initialize"'*) result='{"protocolVersion":1}' ;;
      *'"method":"session/new"'*) result='{"sessionId":"acp-fixture","configOptions":[{"id":"model","currentValue":"[\"fixture\",\"selected\"]","options":[{"group":"fixture","options":[{"value":"[\"fixture\",\"selected\"]"},{"value":"[\"fixture\",\"vendor/model\"]"}]}]}]}' ;;
      *'"method":"session/set_config_option"'*'\"fixture\",\"vendor/model\"'*) result='{"configOptions":[{"id":"model","currentValue":"[\"fixture\",\"vendor/model\"]","options":[{"group":"fixture","options":[{"value":"[\"fixture\",\"selected\"]"},{"value":"[\"fixture\",\"vendor/model\"]"}]}]},{"id":"reasoning_effort","currentValue":"low","options":[{"value":"low"}]}]}' ;;
      *'"method":"session/close"'*) result='{}' ;;
      *) exit 1 ;;
    esac
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
  done
  exit
fi
[ "$2" = headless ] && [ "$3" = --patch ] && [ -f "$4" ] && [ "$5" = --json ] || exit 1
echo '{"type":"final","sessionId":"dsh1","text":"ok","reason":{"kind":"completed"}}'
"#,
        );
        let dsh = home.join("dsh-work");
        let headless = dsh.join("profiles/headless/cordis.patch.yml");
        for (name, contents) in [
            ("cordis.patch.yml", "home patch"),
            ("profiles/web/cordis.patch.yml", "web patch"),
            ("profiles/web/cordis.yml", "web control"),
            ("profiles/web/package.json", "{}"),
            ("profiles/web/compatibility.json", "{}"),
            ("profiles/headless/cordis.patch.yml", "control"),
            (".credentials.yaml", "fixture token"),
            (".env", "DSH_TEST=1"),
        ] {
            let path = dsh.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }
        let clients = f.client.connections().await.unwrap();
        f.client.clis().await.unwrap();
        assert!(!home.join("hermes-roots").exists());
        let hermes = clients.iter().find(|s| s.id == CliId::Hermes).unwrap();
        let expected = home.join(if named { "profiles/work" } else { ".hermes" });
        assert_eq!(Path::new(&hermes.config_path), expected.join("config.yaml"));
        assert_eq!(
            hermes.locations.as_ref().unwrap().execution_root.as_deref(),
            expected.to_str()
        );
        let harness = clients.iter().find(|s| s.id == CliId::Deepseek).unwrap();
        assert_eq!(
            harness.locations.as_ref().unwrap().review_reason,
            Some(TargetReviewReason::DifferentRoots)
        );
        assert_eq!(
            Path::new(&harness.config_path),
            home.join(".dsh/profiles/web/cordis.patch.yml")
        );
        let mut settings = f.client.settings().await.unwrap();
        for cli in &mut settings.clis {
            cli.enabled = matches!(cli.id, CliId::Hermes | CliId::Deepseek);
        }
        f.client.save_settings(&settings).await.unwrap();
        f.client.clis().await.unwrap();
        f.client
            .discover_cli_models(&DiscoverCliModelsRequest {
                cli_id: CliId::Hermes,
                executable: hermes.executable.clone().unwrap(),
                refresh: false,
                model: None,
            })
            .await
            .unwrap();
        let before = harness_tree(&dsh);
        let catalog = f
            .client
            .cli_models(&CliModelsRequest {
                cli_id: CliId::Deepseek,
                refresh: false,
                model: Some("fixture/vendor/model".into()),
            })
            .await
            .unwrap();
        assert_eq!(harness_tree(&dsh), before);
        assert!(
            catalog.model_list_supported && catalog.model_override && catalog.reasoning_override
        );
        assert_eq!(catalog.default_model.as_deref(), Some("fixture/selected"));
        let selected = catalog
            .models
            .iter()
            .find(|model| model.id == "fixture/vendor/model")
            .unwrap();
        assert_eq!(selected.reasoning_efforts_known, Some(true));
        assert_eq!(selected.reasoning_efforts, ["low"]);
        assert_eq!(selected.default_reasoning_effort.as_deref(), Some("low"));
        for id in [CliId::Hermes, CliId::Deepseek] {
            let started = f.client.start(&f.task(id)).await.unwrap();
            f.wait(started.id).await;
        }
        let roots = fs::read_to_string(home.join("hermes-roots")).unwrap();
        assert_eq!(
            roots.lines().collect::<Vec<_>>(),
            vec![expected.to_str().unwrap(); 3]
        );
        assert_eq!(
            fs::read_to_string(home.join("hermes-args"))
                .unwrap()
                .contains("--profile default"),
            !named
        );
        let records = fs::read_to_string(home.join("dsh-roots")).unwrap();
        let invocations: Vec<_> = records
            .lines()
            .map(|line| line.rsplit_once(' ').unwrap())
            .collect();
        assert_eq!(
            invocations
                .iter()
                .map(|(_, profile)| *profile)
                .collect::<Vec<_>>(),
            ["", "web", "acp", "acp", "web", "headless", "headless"]
        );
        for index in [0, 4, 5, 6] {
            assert_eq!(Path::new(invocations[index].0), dsh);
        }
        let web_home = Path::new(invocations[1].0);
        let acp_home = Path::new(invocations[2].0);
        assert_ne!(web_home, acp_home);
        assert_eq!(Path::new(invocations[3].0), acp_home);
        for root in [web_home, acp_home] {
            assert!(!root.starts_with(&dsh));
            assert!(!root.exists());
        }
        f.client
            .install_mcp(&InstallMcpRequest {
                confirm_target: true,
                ..install_request(harness)
            })
            .await
            .unwrap();
        assert_eq!(fs::read_to_string(headless).unwrap(), "control");
        assert!(home.join(".dsh/skills/pivor/SKILL.md").is_file());
        f.stop().await;
    }
}

fn harness_tree(root: &Path) -> BTreeMap<PathBuf, (SystemTime, Option<Vec<u8>>)> {
    fn walk(
        root: &Path,
        path: &Path,
        manifest: &mut BTreeMap<PathBuf, (SystemTime, Option<Vec<u8>>)>,
    ) {
        let metadata = fs::symlink_metadata(path).unwrap();
        let contents = if metadata.is_dir() {
            for child in fs::read_dir(path).unwrap() {
                walk(root, &child.unwrap().path(), manifest);
            }
            None
        } else {
            Some(fs::read(path).unwrap())
        };
        manifest.insert(
            path.strip_prefix(root).unwrap().into(),
            (metadata.modified().unwrap(), contents),
        );
    }
    let mut manifest = BTreeMap::new();
    walk(root, root, &mut manifest);
    manifest
}

async fn wait_for_file(path: &Path) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !path.is_file() {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn queued_tasks_keep_their_snapshot_and_late_model_results_stay_with_the_old_root() {
    let f = Fixture::start(&[]).await;
    let root = &f.root;
    script(
        &root.join("bin/codex"),
        r#"
if [ "$1" = --version ]; then echo 'codex-cli 1.2.3'; exit 0; fi
profile=${CODEX_HOME##*/}
if [ "$1" = app-server ]; then
  read init
  echo '{"id":1,"result":{}}'
  read initialized
  read list
  echo "$profile" >> "$HOME/queries"
  if [ "$profile" = low ]; then
    touch "$HOME/pending"
    while [ ! -f "$HOME/release" ]; do sleep 0.02; done
  fi
  printf '{"id":2,"result":{"data":[{"model":"%s","isDefault":true,"supportedReasoningEfforts":[{"reasoningEffort":"%s"}]}]}}\n' "$profile" "$profile"
  read config
  echo '{"id":3,"result":{"config":{}}}'
  exit 0
fi
echo "$profile" >> "$HOME/tasks"
while [ ! -f "$HOME/release" ]; do sleep 0.02; done
printf '%s\n' '{"type":"thread.started","thread_id":"fixture"}' '{"type":"item.completed","item":{"type":"agent_message","text":"ok"}}' '{"type":"turn.completed"}'
"#,
    );
    let mut settings = f.client.settings().await.unwrap();
    settings.max_concurrent_tasks = 1;
    f.client.save_settings(&settings).await.unwrap();
    fs::write(root.join("shell"), "export CODEX_HOME=$HOME/low").unwrap();
    f.scan(CliId::Codex).await;
    let first = f.client.start(&f.task(CliId::Codex)).await.unwrap();
    wait_for_file(&root.join("tasks")).await;
    let queued = f.client.start(&f.task(CliId::Codex)).await.unwrap();
    assert_eq!(queued.state, TaskState::Queued);
    let client = f.client.clone();
    let query = CliModelsRequest {
        cli_id: CliId::Codex,
        refresh: false,
        model: None,
    };
    let old = tokio::spawn(async move { client.cli_models(&query).await.unwrap() });
    wait_for_file(&root.join("pending")).await;
    fs::write(root.join("shell"), "export CODEX_HOME=$HOME/high").unwrap();
    f.scan(CliId::Codex).await;
    let query = CliModelsRequest {
        cli_id: CliId::Codex,
        refresh: false,
        model: None,
    };
    let new = tokio::time::timeout(Duration::from_secs(4), f.client.cli_models(&query))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(new.models[0].id, "high");
    fs::write(root.join("release"), "").unwrap();
    assert_eq!(old.await.unwrap().models[0].id, "low");
    assert_eq!(
        f.client.cli_models(&query).await.unwrap().models[0].id,
        "high"
    );
    let status = f
        .client
        .clis()
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.config.id == CliId::Codex)
        .unwrap();
    assert_eq!(status.capabilities.reasoning_efforts, ["high"]);
    assert_eq!(
        fs::read_to_string(root.join("queries")).unwrap(),
        "low\nhigh\n"
    );
    f.wait(first.id).await;
    f.wait(queued.id).await;
    let new = f.client.start(&f.task(CliId::Codex)).await.unwrap();
    f.wait(new.id).await;
    assert_eq!(
        fs::read_to_string(root.join("tasks")).unwrap(),
        "low\nlow\nhigh\n"
    );
    f.stop().await;
}
