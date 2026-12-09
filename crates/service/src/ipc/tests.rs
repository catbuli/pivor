use super::*;
use std::{
    os::unix::fs::{PermissionsExt, symlink},
    process::Command,
    time::Duration,
};

struct Fixture {
    data: tempfile::TempDir,
    dir: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let data = tempfile::tempdir().unwrap();
        let dir = ipc_dir(data.path());
        Self { data, dir }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir).or_else(|_| fs::remove_file(&self.dir));
    }
}

#[test]
fn ipc_buckets_are_private_stable_and_isolated_by_normalized_data_directory() {
    let temp = tempfile::tempdir().unwrap();
    let first = temp.path().join("first");
    let second = temp.path().join("second");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&second).unwrap();
    let dir = ipc_dir(&first);
    let uid = unsafe { libc::geteuid() };
    assert_eq!(
        dir.parent().unwrap(),
        Path::new(&format!("/tmp/pivor-ipc-{uid}"))
    );
    let bucket = dir.file_name().unwrap().to_str().unwrap();
    assert_eq!(bucket.len(), 32);
    assert!(bucket.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert_eq!(dir, ipc_dir(&first));
    assert_ne!(dir, ipc_dir(&second));
    let alias = temp.path().join("alias");
    symlink(&first, &alias).unwrap();
    assert_eq!(dir, ipc_dir(&alias));
    let missing = temp.path().join("missing");
    assert_eq!(ipc_dir(&missing), ipc_dir(&missing));
    assert_ne!(dir, ipc_dir(&missing));
}

#[test]
fn prepares_private_ipc_and_atomic_completion_file() {
    let fixture = Fixture::new();
    let dir = &fixture.dir;
    assert!(prepare_task(fixture.data.path(), "fixture").is_some());
    fs::set_permissions(dir, fs::Permissions::from_mode(0o2755)).unwrap();
    let task: TaskRecord = serde_json::from_value(serde_json::json!({
        "id": "fixture", "session_id": "fixture", "cli_id": "codex", "cwd": "/workspace",
        "prompt": "test", "state": "succeeded", "created_at": "2025-01-01T00:00:00Z",
        "updated_at": "2025-01-01T00:00:00Z", "output": "private output",
        "output_truncated": false, "events": []
    }))
    .unwrap();
    let command = prepare_task(fixture.data.path(), &task.id).unwrap();
    for directory in [dir.parent().unwrap(), dir.as_path()] {
        let metadata = fs::symlink_metadata(directory).unwrap();
        assert!(metadata.is_dir());
        assert_eq!(metadata.permissions().mode() & 0o7777, 0o700);
    }
    assert!(mark_done(fixture.data.path(), &task));
    assert_eq!(
        dir.join("fixture.done")
            .metadata()
            .unwrap()
            .permissions()
            .mode()
            & 0o7777,
        0o600
    );
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    let output = Command::new("sh").args(["-c", &command]).output().unwrap();
    assert!(output.status.success());
    let payload: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(payload["output"], task.output);
}

#[test]
fn preparation_repairs_both_directory_permissions_and_rejects_invalid_parents() {
    let temp = tempfile::tempdir().unwrap();
    let parent = temp.path().join("private");
    let dir = parent.join("bucket");
    fs::create_dir(&parent).unwrap();
    fs::create_dir(&dir).unwrap();
    for directory in [&parent, &dir] {
        fs::set_permissions(directory, fs::Permissions::from_mode(0o2755)).unwrap();
    }
    prepare_dir(&dir).unwrap();
    for directory in [&parent, &dir] {
        assert_eq!(
            directory.metadata().unwrap().permissions().mode() & 0o7777,
            0o700
        );
    }
    fs::remove_dir(&dir).unwrap();
    fs::remove_dir(&parent).unwrap();
    fs::write(&parent, "blocked").unwrap();
    assert!(prepare_dir(&dir).is_err());
    fs::remove_file(&parent).unwrap();
    let other = tempfile::tempdir().unwrap();
    symlink(other.path(), &parent).unwrap();
    assert!(prepare_dir(&dir).is_err());
    assert!(!other.path().join("bucket").exists());
}

#[tokio::test]
async fn wait_command_quotes_both_paths_while_polling() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("directory with 'quotes' and $literal");
    fs::create_dir(&dir).unwrap();
    let path = dir.join("task with 'quotes' and $literal.done");
    let command = wait_command(&dir, &path).unwrap();
    let writer = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        fs::write(path, b"{\"state\":\"succeeded\"}\n").unwrap();
    });
    let output = tokio::time::timeout(
        Duration::from_secs(3),
        tokio::process::Command::new("sh")
            .args(["-c", &command])
            .kill_on_drop(true)
            .output(),
    )
    .await
    .unwrap()
    .unwrap();
    writer.await.unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"{\"state\":\"succeeded\"}\n");
    assert!(output.stderr.is_empty());
}

#[tokio::test]
async fn wait_command_fails_fast_when_the_directory_is_missing() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("missing");
    let command = wait_command(&dir, &dir.join("task.done")).unwrap();
    let output = tokio::time::timeout(
        Duration::from_secs(2),
        tokio::process::Command::new("sh")
            .args(["-c", &command])
            .kill_on_drop(true)
            .output(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("task_wait"));
    assert!(output.stdout.is_empty());
}

#[tokio::test]
async fn wait_command_fails_fast_when_the_directory_is_not_searchable() {
    let temp = tempfile::tempdir_in("/tmp").unwrap();
    let dir = temp.path().join("inaccessible");
    fs::create_dir(&dir).unwrap();
    let command = wait_command(&dir, &dir.join("task.done")).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
    let mut process = tokio::process::Command::new("sh");
    if unsafe { libc::geteuid() } == 0 {
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o755)).unwrap();
        process.uid(65534);
    }
    let output = tokio::time::timeout(
        Duration::from_secs(2),
        process.args(["-c", &command]).kill_on_drop(true).output(),
    )
    .await;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let output = output.unwrap().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("task_wait"));
    assert!(output.stdout.is_empty());
}

#[tokio::test]
async fn wait_command_keeps_waiting_until_the_completion_marker_is_written() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("task.done");
    let command = wait_command(temp.path(), &path).unwrap();
    let mut child = tokio::process::Command::new("sh")
        .args(["-c", &command])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(600), child.wait())
            .await
            .is_err()
    );
    fs::write(path, b"{\"state\":\"succeeded\"}\n").unwrap();
    let output = tokio::time::timeout(Duration::from_secs(2), child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"{\"state\":\"succeeded\"}\n");
    assert!(output.stderr.is_empty());
}

#[test]
fn unavailable_or_symlinked_ipc_directory_omits_the_wait_command() {
    let fixture = Fixture::new();
    let dir = &fixture.dir;
    assert!(prepare_task(fixture.data.path(), "fixture").is_some());
    fs::remove_dir(dir).unwrap();
    fs::write(dir, "").unwrap();
    assert!(prepare_task(fixture.data.path(), "fixture").is_none());
    fs::remove_file(dir).unwrap();
    let other = tempfile::tempdir().unwrap();
    symlink(other.path(), dir).unwrap();
    assert!(prepare_task(fixture.data.path(), "fixture").is_none());
    assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn wait_command_backs_off_sleep_interval_after_initial_fast_polls() {
    let temp = tempfile::tempdir().unwrap();
    let bin = temp.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let log = temp.path().join("sleeps.log");
    let done = temp.path().join("task.done");
    let fake_sleep = bin.join("sleep");
    fs::write(
            &fake_sleep,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$1\" >> '{}'\ncount=$(wc -l < '{}')\nif [ \"$count\" -ge 27 ]; then\n    printf '{{\"state\":\"succeeded\"}}\\n' > '{}'\nfi\n",
                log.display(),
                log.display(),
                done.display()
            ),
        )
        .unwrap();
    fs::set_permissions(&fake_sleep, fs::Permissions::from_mode(0o755)).unwrap();
    let command = wait_command(temp.path(), &done).unwrap();
    let path_env = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let output = tokio::time::timeout(
        Duration::from_secs(3),
        tokio::process::Command::new("sh")
            .args(["-c", &command])
            .env("PATH", path_env)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"{\"state\":\"succeeded\"}\n");
    let recorded: Vec<String> = fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(recorded.len(), 27);
    assert!(recorded[..25].iter().all(|value| value == "0.2"));
    assert!(recorded[25..].iter().all(|value| value == "1"));
}
