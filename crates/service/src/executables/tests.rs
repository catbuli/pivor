#[cfg(unix)]
use super::{
    environment::{parse_shell_environment, probe_shell_environment},
    probe::STARTUP_FAILURE_TTL,
};
#[cfg(unix)]
use std::time::Duration;

use super::*;

fn executable(path: &Path, body: &[u8]) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path.to_path_buf()
}

fn binary_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.into()
    }
}

#[test]
fn shares_ordered_search_paths_across_every_cli() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first installation with spaces");
    let second = dir.path().join("other installation");
    let environment = ExecutableEnvironment::from_paths([
        first.clone(),
        PathBuf::from("relative"),
        PathBuf::new(),
        second.clone(),
        first.clone(),
    ]);
    assert_eq!(
        std::env::split_paths(&environment.path).collect::<Vec<_>>(),
        vec![first.clone(), second.clone()]
    );
    for id in CliId::ALL {
        let entry = executable(&second.join(binary_name(id.executable())), b"cli");
        assert_eq!(environment.resolve(id, id.executable()), Some(entry));
        let preferred = executable(&first.join(binary_name(id.executable())), b"cli");
        assert_eq!(environment.resolve(id, id.executable()), Some(preferred));
    }
}

#[test]
fn shares_common_installation_directories_and_rechecks_files() {
    let home = tempfile::tempdir().unwrap();
    let environment = ExecutableEnvironment::from_paths(common_bin_directories(Some(home.path())));
    for id in [CliId::Codex, CliId::Hermes, CliId::Claude] {
        let entry = executable(
            &home
                .path()
                .join(".local/bin")
                .join(binary_name(id.executable())),
            b"cli",
        );
        assert_eq!(
            environment.resolve(id, id.executable()),
            Some(entry.clone())
        );
        std::fs::remove_file(entry).unwrap();
    }
    let missing = home.path().join(binary_name("missing"));
    assert_eq!(
        environment.resolve(CliId::Codex, missing.to_str().unwrap()),
        None
    );
}

#[cfg(unix)]
#[test]
fn adds_only_existing_toolchain_directories_and_the_latest_nvm_bin() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let existing = [
        ".volta/bin",
        ".local/share/mise/shims",
        ".bun/bin",
        ".local/share/pnpm",
        ".fnm/current/bin",
        ".nvm/current/bin",
        #[cfg(target_os = "macos")]
        "Library/Application Support/fnm/current/bin",
    ];
    for directory in existing {
        std::fs::create_dir_all(home.join(directory)).unwrap();
    }
    std::fs::create_dir(home.join(".asdf")).unwrap();
    std::fs::write(home.join(".asdf/shims"), b"file").unwrap();

    let versions = home.join(".nvm/versions/node");
    let latest = versions.join("v18.10.12/bin");
    for directory in [
        "v9.99.99/bin",
        "v18.9.99/bin",
        "v18.10.9/bin",
        "v18.10.12/bin",
        "v19.0.0",
        "v20.0.0",
        "unknown/bin",
    ] {
        std::fs::create_dir_all(versions.join(directory)).unwrap();
    }
    std::fs::write(versions.join("v20.0.0/bin"), b"file").unwrap();

    let paths = common_bin_directories(Some(home));
    for directory in existing {
        assert!(paths.contains(&home.join(directory)), "{directory}");
    }
    for directory in [
        ".mise/shims",
        ".asdf/shims",
        ".npm-global/bin",
        "Library/pnpm",
    ] {
        assert!(!paths.contains(&home.join(directory)), "{directory}");
    }
    assert_eq!(
        paths
            .iter()
            .filter(|path| path.starts_with(&versions))
            .collect::<Vec<_>>(),
        [&latest]
    );
    assert_eq!(
        paths.contains(&PathBuf::from("/usr/local/sbin")),
        Path::new("/usr/local/sbin").is_dir()
    );
    #[cfg(target_os = "macos")]
    assert_eq!(
        paths.contains(&PathBuf::from("/opt/homebrew/sbin")),
        Path::new("/opt/homebrew/sbin").is_dir()
    );
}

#[test]
fn explicit_and_invalid_paths_never_select_a_different_installation() {
    let dir = tempfile::tempdir().unwrap();
    let installed = executable(&dir.path().join(binary_name("zcode")), b"cli");
    let environment = ExecutableEnvironment::from_paths([dir.path().to_path_buf()]);
    let missing = dir.path().join("missing").join(binary_name("zcode"));
    for requested in [missing.to_str().unwrap(), "relative/zcode", ".", ""] {
        assert_eq!(
            environment.resolve_with_candidates(
                CliId::Zcode,
                requested,
                std::slice::from_ref(&installed)
            ),
            None
        );
    }
    assert_eq!(
        environment.resolve(CliId::Zcode, installed.to_str().unwrap()),
        Some(installed)
    );
}

#[cfg(unix)]
#[test]
fn validates_bundle_candidates_and_preserves_launcher_symlinks() {
    use std::os::unix::{fs::PermissionsExt, fs::symlink};
    let dir = tempfile::tempdir().unwrap();
    let bundle = executable(&dir.path().join("ZCode.app/bin/zcode.cjs"), b"cli");
    let unusable = dir.path().join("not-executable");
    std::fs::write(&unusable, b"cli").unwrap();
    std::fs::set_permissions(&unusable, std::fs::Permissions::from_mode(0o644)).unwrap();
    let candidates = vec![dir.path().to_path_buf(), unusable, bundle.clone()];
    let environment = ExecutableEnvironment::from_paths([dir.path().to_path_buf()]);
    assert_eq!(
        environment.resolve_with_candidates(CliId::Zcode, "zcode", &candidates),
        Some(bundle.clone())
    );
    let launcher = dir.path().join("zcode");
    symlink(&bundle, &launcher).unwrap();
    assert_eq!(
        environment.resolve_with_candidates(CliId::Zcode, "zcode", &candidates),
        Some(launcher.clone())
    );
    assert_eq!(
        environment.resolve(CliId::Zcode, launcher.to_str().unwrap()),
        Some(launcher)
    );
}

#[cfg(windows)]
#[test]
fn rejects_batch_shims_including_uppercase_extensions() {
    let dir = tempfile::tempdir().unwrap();
    let environment = ExecutableEnvironment::from_paths([dir.path().to_path_buf()]);
    for name in ["codex.cmd", "codex.BAT", "codex.CMD"] {
        let shim = executable(&dir.path().join(name), b"@echo off");
        assert_eq!(
            environment.resolve(CliId::Codex, shim.to_str().unwrap()),
            None
        );
    }
    let entry = executable(&dir.path().join("codex.exe"), b"cli");
    assert_eq!(environment.resolve(CliId::Codex, "codex"), Some(entry));
}

#[cfg(unix)]
#[tokio::test]
async fn discovers_every_cli_without_bypassing_failed_or_valid_launchers() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("broken installation");
    let second = dir.path().join("working launchers");
    let third = dir.path().join("other installation");
    let environment = Arc::new(ExecutableEnvironment::from_paths([
        first.clone(),
        second.clone(),
        third.clone(),
        first.clone(),
    ]));
    executable(
        &third.join("pivor-fixture-runtime"),
        b"#!/bin/sh\nprintf 'fixture-cli 1.0.0\\n'\n",
    );
    for id in CliId::ALL {
        let broken = executable(
            &first.join(id.executable()),
            b"#!/bin/sh\nprintf 'required helper not found\\n' >&2\nexit 127\n",
        );
        let launcher = executable(
            &second.join(id.executable()),
            b"#!/bin/sh\nexec pivor-fixture-runtime \"$@\"\n",
        );
        let linked = third.join(id.executable());
        symlink(&launcher, &linked).unwrap();
        let result = environment
            .discover_with_candidates(id, id.executable(), ExecutableDiscoveryMode::Full, &[])
            .await
            .unwrap();
        assert_eq!(result.resolved_path.as_deref(), broken.to_str());
        assert!(!result.truncated);
        assert_eq!(
            result
                .candidates
                .iter()
                .map(|item| item.path.as_str())
                .collect::<Vec<_>>(),
            [
                broken.to_str().unwrap(),
                launcher.to_str().unwrap(),
                linked.to_str().unwrap()
            ]
        );
        assert!(!result.candidates[0].startup_verified);
        assert!(
            result.candidates[0]
                .detail
                .contains("required helper not found"),
            "{}",
            result.candidates[0].detail
        );
        assert!(result.candidates[1].startup_verified);
        assert!(result.candidates[2].startup_verified);
        assert_eq!(
            environment.resolve(id, id.executable()),
            Some(broken.clone())
        );
        let explicit = environment
            .discover_with_candidates(
                id,
                launcher.to_str().unwrap(),
                ExecutableDiscoveryMode::Full,
                &[],
            )
            .await
            .unwrap();
        assert_eq!(explicit.resolved_path.as_deref(), launcher.to_str());
        assert_eq!(explicit.candidates[0].path, launcher.to_str().unwrap());
        assert_eq!(explicit.candidates.len(), 3);
        let missing = dir.path().join("missing").join(id.executable());
        let missing = environment
            .discover_with_candidates(
                id,
                missing.to_str().unwrap(),
                ExecutableDiscoveryMode::Full,
                &[],
            )
            .await
            .unwrap();
        assert!(missing.resolved_path.is_none());
        assert_eq!(missing.candidates.len(), 3);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn listing_preserves_default_order_and_appends_custom_paths_without_running_any_cli() {
    let dir = tempfile::tempdir().unwrap();
    let script = b"#!/bin/sh\nprintf x >> \"$0.ran\"\n";
    let first = executable(&dir.path().join("shell/hermes"), script);
    let second = executable(&dir.path().join("service/hermes"), script);
    let custom = executable(&dir.path().join("custom/hermes"), script);
    let environment = Arc::new(ExecutableEnvironment::from_sources(
        [
            (dir.path().join("shell"), DiscoverySource::ShellPath),
            (dir.path().join("service"), DiscoverySource::ServicePath),
        ],
        None,
    ));
    for selected in [&custom, &second] {
        let list = environment
            .discover_with_candidates(
                CliId::Hermes,
                selected.to_str().unwrap(),
                ExecutableDiscoveryMode::List,
                std::slice::from_ref(&first),
            )
            .await
            .unwrap();
        assert_eq!(list.preferred_path.as_deref(), first.to_str());
        assert_eq!(list.resolved_path.as_deref(), selected.to_str());
        assert_eq!(
            list.candidates.len(),
            if selected == &custom { 3 } else { 2 }
        );
        assert_eq!(list.candidates[0].path, first.to_str().unwrap());
        assert_eq!(
            list.candidates[0].discovered_via,
            Some(DiscoverySource::ShellPath)
        );
        assert_eq!(list.candidates[1].path, second.to_str().unwrap());
        assert_eq!(
            list.candidates[1].discovered_via,
            Some(DiscoverySource::ServicePath)
        );
        assert_eq!(
            list.candidates.last().unwrap().path,
            selected.to_str().unwrap()
        );
        assert!(!list.truncated);
        assert!(
            list.candidates.iter().all(|item| item.startup_checking
                && !item.startup_verified
                && item.version.is_none())
        );
    }
    for path in [first, second, custom] {
        assert!(!path.with_extension("ran").exists());
    }
}

#[cfg(unix)]
#[tokio::test]
async fn checking_one_executable_never_runs_alternatives_or_falls_back_to_the_default() {
    let dir = tempfile::tempdir().unwrap();
    let script = b"#!/bin/sh\nprintf x >> \"$0.ran\"\nprintf 'Hermes Agent v0.23.6\\n'\n";
    let first = executable(&dir.path().join("first/hermes-custom"), script);
    let second = executable(&dir.path().join("second/hermes-custom"), script);
    let default = executable(&dir.path().join("first/hermes"), script);
    let environment = Arc::new(ExecutableEnvironment::from_paths([
        dir.path().join("first"),
        dir.path().join("second"),
    ]));
    for name in ["hermes-custom", first.to_str().unwrap()] {
        let check = environment
            .discover(CliId::Hermes, name, ExecutableDiscoveryMode::Check)
            .await
            .unwrap();
        assert_eq!(check.resolved_path.as_deref(), first.to_str());
        assert_eq!(check.candidates.len(), 1);
        let item = &check.candidates[0];
        assert_eq!(item.path, first.to_str().unwrap());
        assert!(!item.startup_checking);
        assert!(item.startup_verified);
        assert_eq!(item.version.as_deref(), Some("0.23.6"));
        assert!(!check.truncated);
    }
    let missing = environment
        .discover(CliId::Hermes, "missing", ExecutableDiscoveryMode::Check)
        .await
        .unwrap();
    assert!(missing.resolved_path.is_none());
    assert!(missing.candidates.is_empty());
    assert_eq!(std::fs::read(first.with_extension("ran")).unwrap(), b"x");
    assert!(!second.with_extension("ran").exists());
    assert!(!default.with_extension("ran").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn bounds_discovery_and_keeps_the_explicit_entry_first() {
    let dir = tempfile::tempdir().unwrap();
    let paths = (0..MAX_CANDIDATES + 2)
        .map(|index| dir.path().join(index.to_string()))
        .collect::<Vec<_>>();
    for path in &paths {
        executable(
            &path.join("codex"),
            b"#!/bin/sh\nprintf 'fixture-cli 1.0.0\\n'\n",
        );
    }
    let environment = Arc::new(ExecutableEnvironment::from_paths(paths.clone()));
    let result = environment
        .discover(CliId::Codex, "codex", ExecutableDiscoveryMode::Full)
        .await
        .unwrap();
    assert!(result.truncated);
    assert_eq!(result.candidates.len(), MAX_CANDIDATES);
    assert!(
        result
            .candidates
            .iter()
            .all(|candidate| candidate.startup_verified)
    );
    let selected = paths.last().unwrap().join("codex");
    let list = environment
        .discover(
            CliId::Codex,
            selected.to_str().unwrap(),
            ExecutableDiscoveryMode::List,
        )
        .await
        .unwrap();
    assert!(list.truncated);
    assert_eq!(list.candidates.len(), MAX_CANDIDATES);
    assert_eq!(
        list.preferred_path.as_deref(),
        paths[0].join("codex").to_str()
    );
    assert_eq!(list.resolved_path.as_deref(), selected.to_str());
    assert_eq!(
        list.candidates.last().unwrap().path,
        selected.to_str().unwrap()
    );
    let explicit = environment
        .discover(
            CliId::Codex,
            selected.to_str().unwrap(),
            ExecutableDiscoveryMode::Full,
        )
        .await
        .unwrap();
    assert_eq!(explicit.candidates[0].path, selected.to_str().unwrap());
    assert!(explicit.truncated);
}

#[cfg(unix)]
#[test]
fn parses_only_framed_path_and_whitelisted_variables_as_os_strings() {
    use std::os::unix::ffi::OsStrExt;
    let bytes = b"PATH=/wrong\0CODEX_HOME=/wrong\0probe-start\0\
        OPENAI_API_KEY=ignored\0PATH=/tools with spaces:/line\nbreak/\xff\0\
        HTTP_PROXY=one=two\0HTTPS_PROXY=upper\0ALL_PROXY=upper\0NO_PROXY=\0\
        http_proxy=lower\0https_proxy=lower\0all_proxy=lower\0no_proxy=lower\0\
        SSL_CERT_FILE=/cert\xff\0NODE_EXTRA_CA_CERTS=/nodes\0DSH_HOME=/dsh\0HERMES_HOME=/hermes\0\
        \0probe-end\0PATH=/wrong-again\0DSH_HOME=/wrong\0";
    let parsed = parse_shell_environment(bytes, "probe").unwrap();
    assert_eq!(
        parsed.path.as_bytes(),
        b"/tools with spaces:/line\nbreak/\xff"
    );
    assert_eq!(parsed.variables.len(), 12);
    for (key, value) in [
        ("HTTP_PROXY", &b"one=two"[..]),
        ("HTTPS_PROXY", b"upper"),
        ("ALL_PROXY", b"upper"),
        ("NO_PROXY", b""),
        ("http_proxy", b"lower"),
        ("https_proxy", b"lower"),
        ("all_proxy", b"lower"),
        ("no_proxy", b"lower"),
        ("SSL_CERT_FILE", b"/cert\xff"),
        ("NODE_EXTRA_CA_CERTS", b"/nodes"),
        ("DSH_HOME", b"/dsh"),
        ("HERMES_HOME", b"/hermes"),
    ] {
        assert_eq!(parsed.variables[key].as_bytes(), value);
    }
    assert!(!parsed.variables.contains_key("OPENAI_API_KEY"));
    assert!(!parsed.variables.contains_key("CODEX_HOME"));
    assert!(parse_shell_environment(b"PATH=/tools\0", "probe").is_none());
    assert!(parse_shell_environment(b"\0probe-start\0PATH=/tools\0", "probe").is_none());
    assert!(
        parse_shell_environment(b"probe-start\0HERMES_HOME=/hermes\0probe-end\0", "probe")
            .is_none()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn configuration_export_uses_the_task_directory_and_recovered_native_home() {
    const CHILD: &str = "PIVOR_TEST_CONFIG_EXPORT_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = tokio::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "executables::tests::configuration_export_uses_the_task_directory_and_recovered_native_home"])
            .env(CHILD, "1")
            .env("FORCE_COLOR", "1")
            .env_remove("DSH_HOME")
            .output()
            .await
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().join("task with spaces");
    std::fs::create_dir(&cwd).unwrap();
    let cli = executable(
        &dir.path().join("exporter"),
        b"#!/bin/sh\n[ -z \"${FORCE_COLOR+x}\" ] && [ \"$NO_COLOR\" = 1 ] || exit 1\nprintf '%s\\n' \"$DSH_HOME\"\n/bin/pwd\n",
    );
    let mut environment = ExecutableEnvironment::from_paths([PathBuf::from("/usr/bin")]);
    environment
        .shell_variables
        .insert("DSH_HOME", "/recovered/native/home".into());
    let (output, diagnostics) = environment
        .configuration_output(CliId::Deepseek, &cli, &[], &cwd)
        .await
        .unwrap();
    assert!(diagnostics.is_empty());
    let expected = format!(
        "/recovered/native/home\n{}\n",
        cwd.canonicalize().unwrap().display()
    );
    assert_eq!(String::from_utf8(output).unwrap(), expected);
    let warning = executable(
        &dir.path().join("warning"),
        b"#!/bin/sh\nprintf '[]\\n'\nprintf 'patch: name mismatch for llm-deepseek\\n' >&2\n",
    );
    let (output, diagnostics) = environment
        .configuration_output(CliId::Deepseek, &warning, &[], &cwd)
        .await
        .unwrap();
    assert_eq!(output, b"[]\n");
    assert!(
        String::from_utf8(diagnostics)
            .unwrap()
            .contains("name mismatch for llm-deepseek")
    );
    let oversized = executable(
        &dir.path().join("oversized"),
        b"#!/bin/sh\n/usr/bin/head -c 2097153 /dev/zero\n",
    );
    assert!(
        environment
            .configuration_output(CliId::Deepseek, &oversized, &[], &cwd)
            .await
            .unwrap_err()
            .contains("2048 KiB")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn all_cli_entry_points_normalize_output_and_preserve_native_authentication() {
    use pivor_core::{CliConfig, PermissionMode, StartTaskRequest};

    const CHILD: &str = "PIVOR_TEST_NORMALIZED_CLI_ENVIRONMENT_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = tokio::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "executables::tests::all_cli_entry_points_normalize_output_and_preserve_native_authentication"])
            .env(CHILD, "1")
            .env("FORCE_COLOR", "2")
            .env("NO_COLOR", "0")
            .env("CODEX_THREAD_ID", "parent-thread")
            .env("CODEX_SESSION_ID", "parent-session")
            .env("DSH_HOME", "/fixture/native-home")
            .env("HTTPS_PROXY", "http://fixture-proxy")
            .env("OPENAI_API_KEY", "fixture-native-key")
            .output()
            .await
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let cli = executable(
        &dir.path().join("environment-check"),
        br#"#!/bin/sh
[ "$NO_COLOR" = 1 ] || exit 71
[ -z "${FORCE_COLOR+x}" ] || exit 72
[ -z "${CODEX_THREAD_ID+x}" ] || exit 73
[ -z "${CODEX_SESSION_ID+x}" ] || exit 74
[ "$DSH_HOME" = /fixture/native-home ] || exit 75
[ "$HTTPS_PROXY" = http://fixture-proxy ] || exit 76
[ "$OPENAI_API_KEY" = fixture-native-key ] || exit 77
if [ "$3" = --dump-config ]; then exec /bin/cat fixture-harness.yml; fi
printf 'environment-ok\n'
"#,
    );
    std::fs::write(
        dir.path().join("fixture-harness.yml"),
        r#"- id: agent-default-model
  name: model
  config: {provider: fixture, model: selected}
- {id: llm-deepseek, name: official}
- {id: llm-deepseek-account, name: account-llm}
- {id: llm-pi-ai, name: third-party}
- {id: credentials, name: credentials}
- {id: authorization, name: authorization}
- {id: deepseek-account, name: account}
"#,
    )
    .unwrap();
    let environment = ExecutableEnvironment::from_paths([PathBuf::from("/usr/bin")]);
    environment.check_startup(CliId::Codex, &cli).await.unwrap();
    let model = environment.command(CliId::Codex, &cli, dir.path());
    assert_eq!(
        crate::models::text_query(model, &[]).await.unwrap(),
        "environment-ok\n"
    );
    for id in CliId::ALL {
        let config = CliConfig {
            id,
            enabled: true,
            executable: cli.to_string_lossy().into_owned(),
            model: None,
            reasoning_effort: None,
            permission: PermissionMode::AllowEdits,
            interactive_approval: false,
            auto_review: false,
            codex_sandbox: Default::default(),
            antigravity_sandbox: Default::default(),
            deepseek_sandbox: Default::default(),
        };
        let request = StartTaskRequest {
            cli_id: Some(id),
            agent_id: None,
            cwd: dir.path().to_string_lossy().into_owned(),
            worktree: None,
            prompt: "fixture".into(),
            files: None,
            output_schema: None,
            timeout_secs: None,
            idempotency_key: None,
            model: None,
            reasoning_effort: None,
            permission: None,
            caller: None,
        };
        let mut prepared = crate::clis::prepare_cli_command(
            &config,
            &request,
            dir.path(),
            None,
            &environment,
            dir.path(),
        )
        .await
        .unwrap();
        let output = prepared.command.output().await.unwrap();
        assert!(
            output.status.success(),
            "{id:?}: {:?}",
            output.status.code()
        );
        assert_eq!(output.stdout, b"environment-ok\n");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn sets_only_whitelisted_shell_variables_missing_from_the_service() {
    const CHILD: &str = "PIVOR_TEST_EXECUTABLE_ENVIRONMENT_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = tokio::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "executables::tests::sets_only_whitelisted_shell_variables_missing_from_the_service"])
            .env(CHILD, "1")
            .env("HERMES_HOME", "/service/hermes")
            .env("DSH_HOME", "")
            .env_remove("CODEX_HOME")
            .env_remove("HTTP_PROXY")
            .env_remove("OPENAI_API_KEY")
            .output()
            .await
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}"
        );
        return;
    }

    let mut environment = ExecutableEnvironment::from_paths([PathBuf::from("/tools")]);
    environment.shell_variables = parse_shell_environment(
        b"probe-start\0PATH=/tools\0HERMES_HOME=/shell/hermes\0DSH_HOME=/shell/dsh\0\
            CODEX_HOME=/shell/codex\0HTTP_PROXY=fixture-proxy\0OPENAI_API_KEY=ignored\0probe-end\0",
        "probe",
    )
    .unwrap()
    .variables;
    let mut command = tokio::process::Command::new("/bin/sh");
    command.args(["-c", "printf '%s\\n' \"$PATH\" \"$HERMES_HOME\" \"${DSH_HOME-unset}\" \"$CODEX_HOME\" \"$HTTP_PROXY\" \"${OPENAI_API_KEY-unset}\""]);
    environment.configure_command(&mut command);
    let output = command.output().await.unwrap();
    assert!(output.status.success());
    assert_eq!(
        output.stdout,
        b"/tools\n/service/hermes\n\n/shell/codex\nfixture-proxy\nunset\n"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn reuses_shell_environment_without_expiry_and_coalesces_explicit_refreshes() {
    let dir = tempfile::tempdir().unwrap();
    let shell = executable(
        &dir.path().join("zsh"),
        br##"#!/bin/sh
printf x >> "$PWD/probe-count"
[ "$#:$1:$2:$PIVOR_RESOLVING_ENVIRONMENT" = "3:-l:-c:1" ] || exit 1
PATH="$PWD/$(/bin/cat "$PWD/path-source")"
DSH_HOME="$PATH"
export PATH DSH_HOME
printf 'startup banner\n'
printf 'startup error banner\n' >&2
exec /bin/sh -c "$3"
"##,
    );
    std::fs::write(dir.path().join("path-source"), "install-a").unwrap();
    let first = executable(&dir.path().join("install-a/hermes"), b"cli");
    let second = executable(&dir.path().join("install-b/hermes"), b"cli");
    let discovery = ExecutableDiscovery {
        inherited_path: None,
        home: Some(dir.path().to_path_buf()),
        shell: Some(shell),
        cached: Mutex::new(None),
    };
    let (initial, concurrent) =
        tokio::join!(discovery.environment(false), discovery.environment(false));
    assert!(Arc::ptr_eq(&initial, &concurrent));
    assert_eq!(
        initial.resolve(CliId::Hermes, "hermes"),
        Some(first.canonicalize().unwrap())
    );
    std::fs::write(dir.path().join("path-source"), "install-b").unwrap();
    discovery.cached.lock().await.as_mut().unwrap().checked_at =
        Instant::now() - Duration::from_secs(600);
    assert!(Arc::ptr_eq(&initial, &discovery.environment(false).await));
    assert_eq!(std::fs::read(dir.path().join("probe-count")).unwrap(), b"x");
    let (updated, concurrent) =
        tokio::join!(discovery.environment(true), discovery.environment(true));
    assert!(Arc::ptr_eq(&updated, &concurrent));
    assert_eq!(
        updated.resolve(CliId::Hermes, "hermes"),
        Some(second.canonicalize().unwrap())
    );
    assert_eq!(
        updated.shell_variables["DSH_HOME"],
        second.parent().unwrap().canonicalize().unwrap().as_os_str()
    );
    assert_eq!(
        std::fs::read(dir.path().join("probe-count")).unwrap(),
        b"xx"
    );
    assert!(Arc::ptr_eq(&updated, &discovery.environment(false).await));
}

#[cfg(unix)]
#[tokio::test]
async fn retries_posix_login_with_interactive_mode_for_a_bare_path_or_failure() {
    for login_fails in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let shell = executable(
            &dir.path().join("bash"),
            br##"#!/bin/sh
printf '%s\n' "$1" >> "$PWD/probe-modes"
case "$#:$1:$2:$3" in
3:-l:-c:*)
    [ ! -f "$PWD/login-fails" ] || exit 1
    PATH=:/usr/bin/:/bin:/usr/sbin:/sbin:relative
    script="$3"
    ;;
4:-i:-l:-c)
    PATH="$PWD/tools"
    script="$4"
    ;;
*) exit 1 ;;
esac
export PATH
exec /bin/sh -c "$script"
"##,
        );
        if login_fails {
            std::fs::write(dir.path().join("login-fails"), b"").unwrap();
        }
        let tools = dir.path().canonicalize().unwrap().join("tools");
        std::fs::create_dir(&tools).unwrap();
        let environment = user_shell_environment(Some(&shell), Some(dir.path()))
            .await
            .unwrap();
        assert_eq!(environment.path, tools.as_os_str());
        assert_eq!(
            std::fs::read(dir.path().join("probe-modes")).unwrap(),
            b"-l\n-i\n"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn fish_probes_once_with_non_interactive_login_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let shell = executable(
        &dir.path().join("fish"),
        br##"#!/bin/sh
printf x >> "$PWD/probe-count"
[ "$#:$1:$2:$PIVOR_RESOLVING_ENVIRONMENT" = "3:-l:-c:1" ] || exit 1
export PATH=/usr/bin:/bin
exec /bin/sh -c "$3"
"##,
    );
    let environment = user_shell_environment(Some(&shell), Some(dir.path()))
        .await
        .unwrap();
    assert_eq!(environment.path, "/usr/bin:/bin");
    assert_eq!(std::fs::read(dir.path().join("probe-count")).unwrap(), b"x");
}

#[cfg(unix)]
#[tokio::test]
async fn failed_and_unsupported_shells_use_inherited_and_common_paths_with_redacted_logs() {
    use crate::service_log::{CURRENT, ServiceLog};

    for (name, expected_modes) in [
        ("sh", &b"-l\n-i\n"[..]),
        ("fish", b"-l\n"),
        ("nu", b""),
        ("nushell", b""),
        ("unknown-shell", b""),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let shell = executable(
            &dir.path().join(name),
            br##"#!/bin/sh
printf '%s\n' "$1" >> "$PWD/probe-modes"
export HTTP_PROXY=pivor-probe-value
/usr/bin/env -0
printf '%s\n' "$HTTP_PROXY" >&2
exit 1
"##,
        );
        let inherited = executable(&dir.path().join("inherited/codex"), b"cli");
        let fallback = executable(&dir.path().join(".bun/bin/hermes"), b"cli");
        let discovery = ExecutableDiscovery {
            inherited_path: Some(std::env::join_paths([inherited.parent().unwrap()]).unwrap()),
            home: Some(dir.path().to_path_buf()),
            shell: Some(shell),
            cached: Mutex::new(None),
        };
        let log = Arc::new(ServiceLog::new(dir.path().to_path_buf()));
        let environment = CURRENT.scope(log, discovery.environment(false)).await;
        assert_eq!(environment.resolve(CliId::Codex, "codex"), Some(inherited));
        assert_eq!(environment.resolve(CliId::Hermes, "hermes"), Some(fallback));
        assert!(environment.shell_variables.is_empty());
        let modes = dir.path().join("probe-modes");
        let log = std::fs::read_to_string(pivor_client::app_log::path(dir.path())).unwrap();
        if expected_modes.is_empty() {
            assert!(!modes.exists());
            assert!(log.contains("Unsupported shell"));
        } else {
            assert_eq!(std::fs::read(modes).unwrap(), expected_modes);
            assert!(log.contains("-l -c | Shell exited unsuccessfully"));
        }
        assert!(!log.contains("pivor-probe-value"));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn bounds_shell_time_and_output_and_discards_stderr() {
    let dir = tempfile::tempdir().unwrap();
    let timeout = executable(
        &dir.path().join("slow-shell"),
        b"#!/bin/sh\n/bin/sleep 30\n",
    );
    let started = Instant::now();
    let args = ["-l", "-c"];
    let result = probe_shell_environment(
        &timeout,
        Some(dir.path()),
        &args,
        Duration::from_millis(100),
    )
    .await;
    assert!(matches!(result, Err("Shell detection timed out")));
    assert!(started.elapsed() < Duration::from_secs(5));
    let excessive = executable(
        &dir.path().join("noisy-shell"),
        b"#!/bin/sh\n/usr/bin/yes noisy\n",
    );
    let result =
        probe_shell_environment(&excessive, Some(dir.path()), &args, Duration::from_secs(3)).await;
    assert!(matches!(result, Err("Shell output exceeds the limit")));
    let stderr = executable(
        &dir.path().join("stderr-shell"),
        b"#!/bin/sh\n/usr/bin/yes noisy | /usr/bin/head -c 524288 >&2\nexec /bin/sh -c \"$3\"\n",
    );
    assert!(
        probe_shell_environment(&stderr, Some(dir.path()), &args, Duration::from_secs(3))
            .await
            .is_ok()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn launches_cli_and_its_runtime_with_the_same_search_environment() {
    use pivor_core::{CliConfig, PermissionMode, StartTaskRequest};
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("isolated tools");
    executable(
        &bin.join("codex"),
        b"#!/usr/bin/env pivor-fixture-runtime\n",
    );
    executable(
        &bin.join("pivor-fixture-runtime"),
        b"#!/bin/sh\nprintf '%s' \"$PATH\"\n",
    );
    let environment = ExecutableEnvironment::from_paths([bin]);
    let config = CliConfig {
        id: CliId::Codex,
        enabled: true,
        executable: "codex".into(),
        model: None,
        reasoning_effort: None,
        permission: PermissionMode::ReadOnly,
        interactive_approval: false,
        auto_review: false,
        codex_sandbox: Default::default(),
        antigravity_sandbox: Default::default(),
        deepseek_sandbox: Default::default(),
    };
    let request = StartTaskRequest {
        cli_id: Some(CliId::Codex),
        agent_id: None,
        cwd: dir.path().to_string_lossy().into_owned(),
        worktree: None,
        prompt: "fixture".into(),
        files: None,
        output_schema: None,
        timeout_secs: None,
        idempotency_key: None,
        model: None,
        reasoning_effort: None,
        permission: None,
        caller: None,
    };
    let mut prepared = crate::clis::prepare_cli_command(
        &config,
        &request,
        Path::new(&request.cwd),
        None,
        &environment,
        dir.path(),
    )
    .await
    .unwrap();
    let output = prepared.command.output().await.unwrap();
    assert!(output.status.success());
    assert_eq!(
        OsStr::new(std::str::from_utf8(&output.stdout).unwrap()),
        environment.path
    );
}

#[cfg(unix)]
#[tokio::test]
async fn startup_check_rejects_a_broken_shim_and_accepts_an_explicit_cli() {
    let dir = tempfile::tempdir().unwrap();
    let shim = executable(
        &dir.path().join("shims/codex"),
        b"#!/bin/sh\nprintf 'Error: codex not found in PATH\\n' >&2\nexit 127\n",
    );
    let real = executable(
        &dir.path().join("real/codex"),
        b"#!/bin/sh\nprintf 'codex-cli 1.0.0\\n'\n",
    );
    let environment = ExecutableEnvironment::from_paths([shim.parent().unwrap().into()]);
    let selected = environment.resolve(CliId::Codex, "codex").unwrap();
    assert_eq!(selected, shim);
    let error = environment
        .check_startup(CliId::Codex, &selected)
        .await
        .unwrap_err();
    assert!(error.contains("exit code 127"));
    assert!(error.contains("codex not found in PATH"));
    assert!(!error.contains("Some("));
    let selected = environment
        .resolve(CliId::Codex, real.to_str().unwrap())
        .unwrap();
    environment
        .check_startup(CliId::Codex, &selected)
        .await
        .unwrap();
    let missing = dir.path().join("removed/codex");
    assert!(
        environment
            .resolve(CliId::Codex, missing.to_str().unwrap())
            .is_none()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn version_failures_use_bounded_stdout_only_when_stderr_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let environment = ExecutableEnvironment::from_paths([]);
    let cli = executable(
        &dir.path().join("codex"),
        b"#!/bin/sh\nprintf 'update failed\\nretry later\\ntry again\\nhidden line\\n'\nexit 1\n",
    );
    let error = environment
        .check_startup(CliId::Codex, &cli)
        .await
        .unwrap_err();
    assert_eq!(
        error,
        "CLI failed (exit code 1). Error output: update failed retry later try again"
    );
    let error = environment
        .configuration_output(CliId::Codex, &cli, &["config", "export"], dir.path())
        .await
        .unwrap_err();
    assert_eq!(error, "CLI failed (exit code 1)");
    let cli = executable(
        &dir.path().join("other"),
        b"#!/bin/sh\nprintf 'ignore this'\nprintf 'missing runtime' >&2\nexit 1\n",
    );
    let error = environment
        .check_startup(CliId::Codex, &cli)
        .await
        .unwrap_err();
    assert_eq!(
        error,
        "CLI failed (exit code 1). Error output: missing runtime"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn candidate_waits_for_version_output_after_five_seconds() {
    let dir = tempfile::tempdir().unwrap();
    executable(
        &dir.path().join("hermes"),
        b"#!/bin/sh\n/bin/sleep 6\nprintf 'Hermes Agent v0.23.6\\n'\n",
    );
    let environment = Arc::new(ExecutableEnvironment::from_paths([dir.path().to_owned()]));
    let result = environment
        .discover_with_candidates(CliId::Hermes, "hermes", ExecutableDiscoveryMode::Full, &[])
        .await
        .unwrap();
    let candidate = &result.candidates[0];
    assert!(candidate.startup_verified);
    assert_eq!(candidate.startup_timeout_secs, None);
    assert_eq!(candidate.version.as_deref(), Some("0.23.6"));
}

#[cfg(unix)]
#[tokio::test]
async fn startup_checks_cache_and_coalesce_results_and_recheck_changed_files() {
    let dir = tempfile::tempdir().unwrap();
    let count = dir.path().join("checks");
    let cli = executable(
        &dir.path().join("codex"),
        format!(
            "#!/bin/sh\nprintf x >> '{}'\nprintf 'codex-cli 1.0.0\\n'\n",
            count.display()
        )
        .as_bytes(),
    );
    let environment = ExecutableEnvironment::from_paths([dir.path().to_path_buf()]);
    let (first, second) = tokio::join!(
        environment.check_startup(CliId::Codex, &cli),
        environment.check_startup(CliId::Codex, &cli)
    );
    first.unwrap();
    second.unwrap();
    environment.check_startup(CliId::Codex, &cli).await.unwrap();
    assert_eq!(std::fs::read(&count).unwrap(), b"x");
    executable(
        &cli,
        format!(
            "#!/bin/sh\nprintf x >> '{}'\nprintf 'missing runtime\\n' >&2\nexit 127\n",
            count.display()
        )
        .as_bytes(),
    );
    assert!(
        environment
            .check_startup(CliId::Codex, &cli)
            .await
            .unwrap_err()
            .contains("missing runtime")
    );
    assert!(environment.check_startup(CliId::Codex, &cli).await.is_err());
    assert_eq!(std::fs::read(&count).unwrap(), b"xx");
    let check = environment.startup_checks.lock().await[&(CliId::Codex, cli.clone())].clone();
    check.lock().await.as_mut().unwrap().checked_at = Instant::now() - STARTUP_FAILURE_TTL;
    assert!(environment.check_startup(CliId::Codex, &cli).await.is_err());
    assert_eq!(std::fs::read(&count).unwrap(), b"xxx");
    let refreshed = ExecutableEnvironment::from_paths([dir.path().to_path_buf()]);
    assert!(refreshed.check_startup(CliId::Codex, &cli).await.is_err());
    assert_eq!(std::fs::read(&count).unwrap(), b"xxxx");
}

#[cfg(unix)]
#[tokio::test]
async fn startup_check_uses_the_task_path_for_script_runtimes() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("tools with spaces");
    let cli = executable(
        &bin.join("codex"),
        b"#!/usr/bin/env pivor-version-runtime\n",
    );
    executable(
        &bin.join("pivor-version-runtime"),
        b"#!/bin/sh\nprintf 'codex-cli 1.0.0\\n'\n",
    );
    let environment = ExecutableEnvironment::from_paths([bin]);
    environment.check_startup(CliId::Codex, &cli).await.unwrap();
    let sparse = ExecutableEnvironment::from_paths([]);
    let error = sparse.check_startup(CliId::Codex, &cli).await.unwrap_err();
    assert!(error.contains("exit code 127"));
    assert!(error.contains("pivor-version-runtime"));
}

#[cfg(unix)]
#[tokio::test]
async fn startup_checks_bound_time_output_and_descendants() {
    let dir = tempfile::tempdir().unwrap();
    let environment = ExecutableEnvironment::from_paths([]);
    let slow = executable(&dir.path().join("slow"), b"#!/bin/sh\n/bin/sleep 30\n");
    let started = Instant::now();
    let check = environment
        .probe_startup(CliId::Codex, &slow, Duration::from_millis(100))
        .await
        .unwrap();
    assert!(matches!(check, StartupCheck::TimedOut(_)));
    assert!(started.elapsed() < Duration::from_secs(3));
    for stream in ["", " >&2"] {
        let noisy = executable(
            &dir.path().join("noisy"),
            format!("#!/bin/sh\n/usr/bin/yes noisy{stream}\n").as_bytes(),
        );
        assert!(
            environment
                .check_startup(CliId::Codex, &noisy)
                .await
                .unwrap_err()
                .contains("output exceeds")
        );
    }
    let empty = executable(&dir.path().join("empty"), b"#!/bin/sh\nexit 0\n");
    assert!(
        environment
            .check_startup(CliId::Codex, &empty)
            .await
            .unwrap_err()
            .contains("returned no version information")
    );
    let descendant = executable(
        &dir.path().join("descendant"),
        b"#!/bin/sh\n/bin/sleep 30 &\nprintf 'codex-cli 1.0.0\\n'\n",
    );
    let started = Instant::now();
    environment
        .check_startup(CliId::Codex, &descendant)
        .await
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[cfg(unix)]
#[tokio::test]
async fn availability_does_not_run_disabled_clis_and_reports_startup_failures() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("unexpected");
    let cli = executable(
        &dir.path().join("codex"),
        format!("#!/bin/sh\nprintf x > '{}'\nexit 127\n", marker.display()).as_bytes(),
    );
    let environment = Arc::new(ExecutableEnvironment::from_paths([dir
        .path()
        .to_path_buf()]));
    let mut config = pivor_core::Settings::default().clis.remove(0);
    config.enabled = false;
    let status =
        crate::clis::inspect_cli_availability(config.clone(), &environment, Default::default())
            .await;
    assert!(status.resolved_path.is_some());
    assert!(!status.available);
    assert!(!status.startup_verified);
    assert!(!marker.exists());
    config.enabled = true;
    let status =
        crate::clis::inspect_cli_availability(config.clone(), &environment, Default::default())
            .await;
    assert!(!status.available);
    assert!(!status.startup_verified);
    assert!(status.detail.contains("startup check failed"));
    assert!(status.detail.contains("exit code 127"));
    executable(&cli, b"#!/bin/sh\nprintf 'codex-cli 1.0.0\\n'\n");
    let status =
        crate::clis::inspect_cli_availability(config, &environment, Default::default()).await;
    assert!(status.available);
    assert!(status.startup_verified);
}

#[cfg(unix)]
#[tokio::test]
async fn candidates_preserve_first_source_and_only_report_known_bundles_and_bounded_versions() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let bundle = root.join("ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS");
    let other = root.join("Other.app/Contents/MacOS");
    let common = root.join("common");
    let counter = root.join("runs");
    let known = executable(
        &bundle.join("codex"),
        format!(
            "#!/bin/sh\nprintf x >> '{}'\nprintf 'codex-cli v1.2.3-alpha.42 (build 5)\\n' >&2\n",
            counter.display()
        )
        .as_bytes(),
    );
    executable(
        &other.join("codex"),
        b"#!/bin/sh\necho 'unrecognized version'\n",
    );
    executable(&common.join("codex"), b"#!/bin/sh\necho 'codex 1.5.0'\n");
    let environment = Arc::new(ExecutableEnvironment::from_sources(
        [
            (bundle.clone(), DiscoverySource::ShellPath),
            (bundle, DiscoverySource::ServicePath),
            (other, DiscoverySource::ServicePath),
            (common, DiscoverySource::CommonDir),
        ],
        Some(root.to_owned()),
    ));
    let platform = [
        known.clone(),
        executable(
            &root.join("Codex.app/Contents/Resources/codex"),
            b"#!/bin/sh\nexit 1\n",
        ),
    ];
    let scan = environment
        .discover_with_candidates(
            CliId::Codex,
            "codex",
            ExecutableDiscoveryMode::Full,
            &platform,
        )
        .await
        .unwrap();
    assert_eq!(scan.candidates.len(), 4);
    let items = &scan.candidates;
    assert_eq!(items[0].discovered_via, Some(DiscoverySource::ServicePath));
    assert!(
        items[0].startup_verified && items[0].version.is_none() && items[0].bundled_app.is_none()
    );
    assert_eq!(items[1].discovered_via, Some(DiscoverySource::CommonDir));
    assert_eq!(items[1].version.as_deref(), Some("1.5.0"));
    assert_eq!(items[2].discovered_via, Some(DiscoverySource::ShellPath));
    assert_eq!(items[2].bundled_app.as_deref(), Some("ChatGPT"));
    assert_eq!(items[2].version.as_deref(), Some("1.2.3-alpha.42"));
    assert_eq!(scan.resolved_path.as_deref(), Some(items[0].path.as_str()));
    assert_eq!(items[3].discovered_via, Some(DiscoverySource::Platform));
    assert!(!items[3].startup_verified);
    assert_eq!(items[3].bundled_app.as_deref(), Some("Codex"));
    let explicit = environment
        .discover_with_candidates(
            CliId::Codex,
            known.to_str().unwrap(),
            ExecutableDiscoveryMode::Check,
            &[],
        )
        .await
        .unwrap();
    assert_eq!(
        explicit.candidates[0].discovered_via,
        Some(DiscoverySource::ExplicitPath)
    );
    assert_eq!(
        explicit.candidates[0].bundled_app.as_deref(),
        Some("ChatGPT")
    );
    assert_eq!(std::fs::read(counter).unwrap(), b"x");
}

#[cfg(unix)]
#[tokio::test]
async fn manual_bundle_paths_and_symlinks_report_the_same_entry_capabilities() {
    use pivor_core::{CliAccountAuth, Settings};
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let environment = Arc::new(ExecutableEnvironment::from_paths([]));
    for (id, suffix, app, account_auth) in [
        (
            CliId::Codex,
            "Codex.app/Contents/Resources/codex",
            Some("Codex"),
            None,
        ),
        (
            CliId::Claude,
            "claude.app/Contents/MacOS/claude",
            Some("Claude"),
            None,
        ),
        (
            CliId::Claude,
            "Claude/claude-code/v1.2.3/claude",
            Some("Claude"),
            None,
        ),
        (
            CliId::Zcode,
            "ZCode.app/Contents/Resources/glm/zcode.cjs",
            Some("ZCode"),
            Some(CliAccountAuth::ZcodeCodingPlan),
        ),
        (
            CliId::Zcode,
            "Other.app/Contents/Resources/glm/zcode.cjs",
            None,
            None,
        ),
        (CliId::Zcode, "bin/zcode", None, None),
    ] {
        let path = executable(&root.join(suffix), b"#!/bin/sh\necho 1.2.3\n");
        let alias = root.join("links").join(suffix.replace('/', "-"));
        std::fs::create_dir_all(alias.parent().unwrap()).unwrap();
        symlink(&path, &alias).unwrap();
        for entry in [&path, &alias] {
            let mut config = Settings::default()
                .clis
                .into_iter()
                .find(|cli| cli.id == id)
                .unwrap();
            config.executable = entry.to_str().unwrap().into();
            let status =
                crate::clis::inspect_cli_availability(config, &environment, Default::default())
                    .await;
            assert_eq!(status.resolved_path.as_deref(), entry.to_str());
            assert_eq!(status.bundled_app.as_deref(), app);
            assert_eq!(status.capabilities.account_auth, account_auth);
        }
        let discovered = environment
            .discover(id, alias.to_str().unwrap(), ExecutableDiscoveryMode::Check)
            .await
            .unwrap();
        assert_eq!(discovered.candidates[0].bundled_app.as_deref(), app);
    }
}

#[cfg(unix)]
#[test]
fn compares_existing_roots_without_rewriting_paths_or_expanding_shell_values() {
    use std::os::unix::{ffi::OsStringExt, fs::symlink};
    let home = tempfile::tempdir().unwrap();
    let mut env = ExecutableEnvironment::from_sources([], Some(home.path().to_owned()));
    env.isolated_home = None;
    env.service_variables.clear();
    let target = home.path().join(".codex");
    std::fs::create_dir(&target).unwrap();
    let link = home.path().join("alias");
    symlink(&target, &link).unwrap();
    env.shell_variables
        .insert("CODEX_HOME", link.clone().into());
    let roots = env.directories(CliId::Codex);
    assert_eq!(roots.target, target);
    assert_eq!(roots.locations().execution_root.as_deref(), link.to_str());
    assert!(roots.locations().review_reason.is_none());
    for value in [
        OsString::from("~/profile"),
        OsString::new(),
        OsString::from_vec(vec![b'/', 255]),
    ] {
        env.shell_variables.insert("CODEX_HOME", value.clone());
        let roots = env.directories(CliId::Codex);
        assert_eq!(roots.execution, Some(PathBuf::from(value)));
        assert_eq!(
            roots.locations().review_reason,
            Some(pivor_core::TargetReviewReason::CustomUnverified)
        );
        assert!(roots.locations().execution_root.is_none());
    }
}

#[cfg(target_os = "macos")]
#[test]
fn desktop_and_path_selection_are_independent_of_the_installation_manifest() {
    use crate::connections::Connections;
    use pivor_core::{InstallMcpRequest, Settings};
    let directory = tempfile::tempdir().unwrap();
    let home = directory.path();
    let desktop = executable(
        &home.join("Applications/Codex.app/Contents/Resources/codex"),
        b"#!/bin/sh\necho 1.0.0\n",
    );
    let bin = home.join("bin");
    let mut env = ExecutableEnvironment::from_sources(
        [(bin.clone(), DiscoverySource::ShellPath)],
        Some(home.to_owned()),
    );
    env.service_variables.clear();
    env.isolated_home = None;
    let connections = Connections::new(home.join("data"), Arc::new(env)).unwrap();
    let mut settings = Settings::default();
    settings.clis.retain(|config| config.id == CliId::Codex);
    let initial = connections.scan(&settings).remove(0);
    assert_eq!(initial.executable.as_deref(), desktop.to_str());
    assert!(initial.locations.as_ref().unwrap().review_reason.is_none());
    let mut revision = initial.revision;
    for changed in [true, false] {
        let installed = connections
            .install(
                &settings,
                InstallMcpRequest {
                    target_cli_id: CliId::Codex,
                    expected_revision: revision,
                    confirm_target: false,
                    replace: false,
                },
            )
            .unwrap();
        assert_eq!(installed.changed, changed);
        assert!(installed.backup_path.is_none());
        revision = installed.client.revision;
    }
    let command = executable(&bin.join("codex"), b"#!/bin/sh\necho 2.0.0\n");
    assert_eq!(
        connections.scan(&settings)[0].executable.as_deref(),
        command.to_str()
    );
    settings.clis[0].executable = desktop.to_str().unwrap().to_owned();
    assert_eq!(
        connections.scan(&settings)[0].executable.as_deref(),
        desktop.to_str()
    );
    std::fs::remove_file(&desktop).unwrap();
    let missing = connections.scan(&settings).remove(0);
    assert!(missing.executable.is_none() && missing.detected && missing.tracks_client);
    assert_eq!(missing.config_path, initial.config_path);
    assert_eq!(missing.revision, revision);
}
