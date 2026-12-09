#![cfg(unix)]

use pivor_client::ServiceClient;
use std::time::Duration;

#[tokio::test]
async fn foreground_service_stops_on_terminal_interrupt() {
    for signal in [libc::SIGINT, libc::SIGHUP, libc::SIGTERM] {
        stops_on_signal(signal).await;
    }
}

async fn stops_on_signal(signal: i32) {
    let directory = tempfile::tempdir().unwrap();
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_pivor"))
        .arg("--data-dir")
        .arg(directory.path())
        .arg("serve")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if ServiceClient::discover(directory.path()).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let pid = child.id().unwrap();
    assert_eq!(unsafe { libc::kill(pid as i32, signal) }, 0);
    assert!(
        tokio::time::timeout(Duration::from_secs(5), child.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
    assert!(!directory.path().join("runtime.json").exists());
    assert!(directory.path().join("pivor.sqlite3").exists());
    assert_eq!(
        ServiceClient::discover(directory.path())
            .await
            .err()
            .unwrap()
            .code,
        "service_unavailable"
    );
}
