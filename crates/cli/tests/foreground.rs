#![cfg(unix)]

use pivor_client::{
    ServiceClient, desktop_session, desktop_update_stop_snapshot, start_desktop_service,
    stop_desktop_service_for_update, wait_for_service_stop,
};
use pivor_core::{ServiceOrigin, ServiceStart, StopServiceRequest};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    process::{Child, Command},
    time::{sleep, timeout},
};

#[tokio::test]
async fn foreground_service_stops_on_terminal_interrupt() {
    for signal in [libc::SIGINT, libc::SIGHUP, libc::SIGTERM] {
        stops_on_signal(signal).await;
    }
}

fn spawn_service(data: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_pivor"))
        .arg("--data-dir")
        .arg(data)
        .arg("serve")
        .env("PIVOR_CLIENT_HOME", data.join("clients"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap()
}

async fn connect(data: &Path) -> ServiceClient {
    timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(client) = ServiceClient::discover(data).await {
                return client;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap()
}

async fn interrupt(child: &mut Child, signal: i32) {
    let pid = child.id().unwrap();
    assert_eq!(unsafe { libc::kill(pid as i32, signal) }, 0);
    wait_for_exit(child).await;
}

async fn wait_for_exit(child: &mut Child) {
    assert!(
        timeout(Duration::from_secs(5), child.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
}

async fn stops_on_signal(signal: i32) {
    let directory = tempfile::tempdir().unwrap();
    let mut child = spawn_service(directory.path());
    connect(directory.path()).await;
    interrupt(&mut child, signal).await;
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

#[tokio::test]
async fn simultaneous_foreground_starts_share_one_instance() {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path();
    let mut first = spawn_service(data);
    let mut second = spawn_service(data);
    let client = connect(data).await;
    let health = client.health().await.unwrap();
    let duplicate = timeout(Duration::from_secs(8), async {
        tokio::select! {
            result = first.wait() => result.unwrap(),
            result = second.wait() => result.unwrap(),
        }
    })
    .await
    .unwrap();
    assert!(duplicate.success());
    assert_eq!(
        client.health().await.unwrap().instance_id,
        health.instance_id
    );
    client.shutdown().await.unwrap();
    wait_for_exit(&mut first).await;
    wait_for_exit(&mut second).await;
}

#[tokio::test]
async fn desktop_reuses_foreground_service_without_owning_it() {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path();
    let mut server = spawn_service(data);
    let client = connect(data).await;
    let health = client.health().await.unwrap();
    assert_eq!(health.origin, ServiceOrigin::Cli);
    let session = desktop_session(data).unwrap();
    let ServiceStart::Reused(desktop) = start_desktop_service(data, Path::new("must-not-spawn"))
        .await
        .unwrap()
    else {
        panic!("expected the CLI service to be reused")
    };
    assert_eq!(desktop.health.instance_id, health.instance_id);
    assert!(desktop_update_stop_snapshot(data).await.unwrap().is_none());
    stop_desktop_service_for_update(data, None).await.unwrap();
    drop(session);
    sleep(Duration::from_millis(700)).await;
    assert_eq!(
        client.health().await.unwrap().instance_id,
        health.instance_id
    );
    interrupt(&mut server, libc::SIGINT).await;
}

#[tokio::test]
async fn desktop_service_lasts_until_last_desktop_exits_and_never_restarts_on_poll() {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path();
    let executable = Path::new(env!("CARGO_BIN_EXE_pivor"));
    let first = desktop_session(data).unwrap();
    assert!(matches!(
        start_desktop_service(data, executable).await.unwrap(),
        ServiceStart::Started(_)
    ));
    let client = ServiceClient::for_desktop(data).await.unwrap();
    let health = client.health().await.unwrap();
    assert_eq!(health.origin, ServiceOrigin::Desktop);
    let second = desktop_session(data).unwrap();
    let ServiceStart::Reused(shared) = start_desktop_service(data, Path::new("must-not-spawn"))
        .await
        .unwrap()
    else {
        panic!("expected the desktop service to be reused")
    };
    drop(first);
    sleep(Duration::from_millis(700)).await;
    assert_eq!(shared.health.instance_id, health.instance_id);
    let duplicate = spawn_service(data).wait_with_output().await.unwrap();
    assert!(duplicate.status.success());
    let message = String::from_utf8_lossy(&duplicate.stderr);
    assert!(message.contains("already running (desktop)"));
    assert!(message.contains(&health.version));
    assert_eq!(
        client.health().await.unwrap().instance_id,
        health.instance_id
    );
    let rejected = pivor_client::stop_for_switch(
        data,
        &StopServiceRequest {
            instance_id: health.instance_id.clone(),
            active_task_ids: Vec::new(),
        },
    )
    .await
    .unwrap_err();
    assert_eq!(rejected.code, "instance_mismatch");
    assert_eq!(
        client.health().await.unwrap().instance_id,
        health.instance_id
    );
    let snapshot = desktop_update_stop_snapshot(data).await.unwrap().unwrap();
    assert_eq!(snapshot.instance_id, health.instance_id);
    assert!(snapshot.active_tasks.is_empty());
    let request = StopServiceRequest {
        instance_id: snapshot.instance_id,
        active_task_ids: Vec::new(),
    };
    stop_desktop_service_for_update(data, Some(&request))
        .await
        .unwrap();
    assert_eq!(
        client.health().await.unwrap_err().code,
        "service_unavailable"
    );
    assert!(!data.join("runtime.json").exists());
    let ServiceStart::Started(restarted) = start_desktop_service(data, executable).await.unwrap()
    else {
        panic!("expected a fresh desktop service")
    };
    let next = restarted.health;
    assert_ne!(next.instance_id, health.instance_id);
    drop(second);
    wait_for_service_stop(data, &next.instance_id)
        .await
        .unwrap();
    assert!(!data.join("runtime.json").exists());
}

#[tokio::test]
async fn desktop_rejects_incompatible_or_unrelated_services() {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path();
    let other = tempfile::tempdir().unwrap();
    let mut server = spawn_service(data);
    let mut unrelated = spawn_service(other.path());
    let client = connect(data).await;
    let other_client = connect(other.path()).await;
    let _session = desktop_session(data).unwrap();
    let path = data.join("runtime.json");
    let original = std::fs::read(&path).unwrap();
    let mut incompatible: pivor_core::Discovery = serde_json::from_slice(&original).unwrap();
    incompatible.api_version += 1;
    for (bytes, expected) in [
        (
            serde_json::to_vec(&incompatible).unwrap(),
            "incompatible_service",
        ),
        (
            std::fs::read(other.path().join("runtime.json")).unwrap(),
            "instance_mismatch",
        ),
    ] {
        std::fs::write(&path, bytes).unwrap();
        let error = start_desktop_service(data, Path::new("must-not-spawn"))
            .await
            .err()
            .unwrap();
        assert_eq!(error.code, expected);
    }
    std::fs::write(&path, original).unwrap();
    client.shutdown().await.unwrap();
    other_client.shutdown().await.unwrap();
    wait_for_exit(&mut server).await;
    wait_for_exit(&mut unrelated).await;
}
