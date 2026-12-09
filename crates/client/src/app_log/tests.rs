use super::*;
use pivor_core::ServiceLogLevel::{Error, Info, Warn};
use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[test]
fn formats_utc_milliseconds_and_collapses_line_breaks() {
    let line = format_line(
        Info,
        "service/lifecycle",
        "Service\r\n\nstarted",
        Some("Version 0.1.0\rhttp://127.0.0.1:58165"),
    );
    let (timestamp, message) = line.split_once(' ').unwrap();
    assert_eq!(
        chrono::DateTime::parse_from_rfc3339(timestamp)
            .unwrap()
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        timestamp
    );
    assert_eq!(
        message,
        "INFO  [service/lifecycle] Service started | Version 0.1.0 http://127.0.0.1:58165\n"
    );
    assert!(
        format_line(Warn, "desktop/runtime", "Disconnected", None)
            .ends_with(" WARN  [desktop/runtime] Disconnected\n")
    );
    assert!(format_line(Error, "cli", "Failed", None).ends_with(" ERROR [cli] Failed\n"));
}

#[test]
fn rotates_above_two_mib_and_keeps_three_private_archives() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let log = ensure_file(&data).unwrap();
    File::options()
        .write(true)
        .open(&log)
        .unwrap()
        .set_len(ROTATE_BYTES)
        .unwrap();
    append(&data, Info, "test", "exact-limit", None).unwrap();
    assert!(!data.join("pivor.log.1").exists());
    for index in 1..=5 {
        append(&data, Info, "test", &format!("rotation-{index}"), None).unwrap();
        if index < 5 {
            File::options()
                .write(true)
                .open(&log)
                .unwrap()
                .set_len(ROTATE_BYTES + 1)
                .unwrap();
        }
    }
    assert!(fs::read_to_string(&log).unwrap().contains("rotation-5"));
    for index in 1..=ARCHIVES {
        let archive = data.join(format!("pivor.log.{index}"));
        let contents = fs::read_to_string(&archive).unwrap();
        assert!(contents.contains(&format!("rotation-{}", 5 - index)));
        #[cfg(unix)]
        assert_private(&archive);
    }
    assert!(!data.join("pivor.log.4").exists());
    #[cfg(unix)]
    {
        assert_private(&log);
        assert_private(&data.join("pivor.log.lock"));
    }
}

#[cfg(unix)]
fn assert_private(file: &Path) {
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        fs::metadata(file).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn processes_wait_for_the_same_lock_and_rotate_without_losing_entries() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let log = ensure_file(data).unwrap();
    let marker = format!("{}\n", "x".repeat(ROTATE_BYTES as usize));
    fs::write(&log, &marker).unwrap();
    let locked = lock(data).unwrap();
    let mut children: Vec<_> = (0..4)
        .map(|worker| {
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "app_log::tests::concurrent_writer"])
                .env("PIVOR_LOG_TEST_DIR", data)
                .env("PIVOR_LOG_TEST_WORKER", worker.to_string())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !(0..4).all(|worker| data.join(format!("ready-{worker}")).exists()) {
        assert!(
            Instant::now() < deadline,
            "Timed out waiting for the writer process to verify the lock"
        );
        assert!(
            children
                .iter_mut()
                .all(|child| child.try_wait().unwrap().is_none())
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(fs::read_to_string(&log).unwrap(), marker);
    assert!(!data.join("pivor.log.1").exists());
    drop(locked);
    for child in children {
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
    }
    assert_eq!(
        fs::read_to_string(data.join("pivor.log.1")).unwrap(),
        marker
    );
    assert!(!data.join("pivor.log.2").exists());
    let contents = fs::read_to_string(&log).unwrap();
    let mut records: Vec<_> = contents
        .lines()
        .map(|line| line.split_once(" [test] ").unwrap().1)
        .collect();
    records.sort_unstable();
    let expected: Vec<_> = (0..4)
        .flat_map(|worker| (0..32).map(move |index| format!("worker-{worker}-{index:02}")))
        .collect();
    assert_eq!(records, expected);
}

#[test]
fn concurrent_writer() {
    let Some(data) = std::env::var_os("PIVOR_LOG_TEST_DIR").map(PathBuf::from) else {
        return;
    };
    let worker = std::env::var("PIVOR_LOG_TEST_WORKER").unwrap();
    let file = private_file(&data.join("pivor.log.lock")).unwrap();
    let error = FileExt::try_lock_exclusive(&file).unwrap_err();
    assert_eq!(
        error.raw_os_error(),
        fs2::lock_contended_error().raw_os_error()
    );
    fs::write(data.join(format!("ready-{worker}")), "").unwrap();
    for index in 0..32 {
        append(
            &data,
            Info,
            "test",
            &format!("worker-{worker}-{index:02}"),
            None,
        )
        .unwrap();
    }
}
