use super::{Store, recover};
use crate::{ipc::ipc_dir, process::ProcessIdentity};
use pivor_core::{TaskRecord, TaskState};
use serde_json::json;
use std::{fs, path::PathBuf};

struct IpcDirectory(PathBuf);

impl Drop for IpcDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn running_task(id: &str) -> TaskRecord {
    let timestamp = crate::now();
    serde_json::from_value(json!({
        "id": id,
        "session_id": id,
        "cli_id": "codex",
        "cwd": "/workspace",
        "prompt": "test recovery",
        "state": "running",
        "created_at": timestamp,
        "updated_at": timestamp,
        "started_at": timestamp,
        "output": "",
        "output_truncated": false,
        "events": []
    }))
    .unwrap()
}

#[tokio::test]
async fn opening_store_does_not_recover_tasks_or_touch_markers() {
    let directory = tempfile::tempdir().unwrap();
    let ipc = IpcDirectory(ipc_dir(directory.path()));
    let path = directory.path().join("pivor.sqlite3");
    let store = Store::open(&path).await.unwrap();
    let task = running_task("running");
    store.insert(task.clone(), None, "{}".into()).await.unwrap();
    drop(store);
    let marker = ipc.0.join("running.done");
    assert!(crate::ipc::mark_done(directory.path(), &task));
    let existing_marker = fs::read(&marker).unwrap();

    let reopened = Store::open(&path).await.unwrap();
    assert_eq!(
        serde_json::to_value(reopened.task(task.id.clone()).await.unwrap()).unwrap(),
        serde_json::to_value(&task).unwrap()
    );
    assert_eq!(fs::read(&marker).unwrap(), existing_marker);

    recover(&reopened, directory.path()).await.unwrap();
    assert_eq!(
        reopened.task(task.id).await.unwrap().state,
        TaskState::Interrupted
    );
    let payload: serde_json::Value = serde_json::from_slice(&fs::read(marker).unwrap()).unwrap();
    assert_eq!(payload["state"], "interrupted");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn opening_store_does_not_signal_recorded_processes() {
    let directory = tempfile::tempdir().unwrap();
    let _ipc = IpcDirectory(ipc_dir(directory.path()));
    let path = directory.path().join("pivor.sqlite3");
    let store = Store::open(&path).await.unwrap();
    let mut child = tokio::process::Command::new("sleep")
        .arg("15")
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id().unwrap();
    let identity = ProcessIdentity {
        pid,
        pgid: Some(pid as i32),
        started_at_us: Some(crate::process::process_start_time(pid).unwrap()),
    };
    let task = running_task("recorded");
    store.insert(task.clone(), None, "{}".into()).await.unwrap();
    store
        .save_task_process(task.id.clone(), identity.clone())
        .await
        .unwrap();
    drop(store);

    let reopened = Store::open(&path).await.unwrap();
    assert!(child.try_wait().unwrap().is_none());
    assert_eq!(
        reopened.task_processes().await.unwrap(),
        vec![(task.id, identity)]
    );
    child.kill().await.unwrap();
}

#[tokio::test]
async fn recovery_preserves_unconfirmed_process_identity() {
    let directory = tempfile::tempdir().unwrap();
    let _ipc = IpcDirectory(ipc_dir(directory.path()));
    let path = directory.path().join("pivor.sqlite3");
    let store = Store::open(&path).await.unwrap();
    let task = running_task("unconfirmed");
    let identity = ProcessIdentity {
        pid: std::process::id(),
        pgid: None,
        started_at_us: None,
    };
    store.insert(task.clone(), None, "{}".into()).await.unwrap();
    store
        .save_task_process(task.id.clone(), identity.clone())
        .await
        .unwrap();
    drop(store);

    let reopened = Store::open(&path).await.unwrap();
    recover(&reopened, directory.path()).await.unwrap();
    let recovered = reopened.task(task.id.clone()).await.unwrap();
    assert_eq!(recovered.state, TaskState::Interrupted);
    assert!(recovered.error.unwrap().contains("could not be verified"));
    assert_eq!(
        reopened.task_processes().await.unwrap(),
        vec![(task.id, identity)]
    );
}
