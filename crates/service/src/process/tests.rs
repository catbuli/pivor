use super::*;
use std::os::unix::process::ExitStatusExt;

fn sleeper() -> Command {
    let mut command = Command::new("sleep");
    command.arg("30");
    command
}

#[tokio::test]
async fn graceful_termination_waits_for_descendants_after_the_leader_exits() {
    use tokio::io::{AsyncBufReadExt, BufReader};

    let directory = tempfile::tempdir().unwrap();
    let mut command = Command::new("sh");
    command.current_dir(directory.path()).args([
        "-c",
        "trap 'exit 0' TERM\n(trap 'sleep 0.2; echo saved > session; exit 0' TERM; echo ready; while :; do sleep 0.05; done) &\nwait",
    ]);
    let mut child = ManagedChild::spawn(command).unwrap();
    let group = child.process_group().unwrap();
    let mut lines = BufReader::new(child.child.stdout.take().unwrap()).lines();
    assert_eq!(lines.next_line().await.unwrap().as_deref(), Some("ready"));
    let status = child.terminate_process_tree_gracefully().await.unwrap();
    assert!(status.success());
    assert!(directory.path().join("session").exists());
    assert!(!group_exists(group).unwrap());
}

#[tokio::test]
async fn matching_identity_terminates_orphaned_process_group() {
    let mut child = ManagedChild::spawn(sleeper()).unwrap();
    let identity = child.identity().unwrap();
    assert_eq!(identity.pgid, Some(identity.pid as i32));
    assert!(identity.started_at_us.is_some());
    let reaper = tokio::spawn(async move { child.child.wait().await.unwrap() });
    assert_eq!(
        tokio::task::spawn_blocking(move || terminate_orphaned_processes(vec![identity]))
            .await
            .unwrap(),
        vec![OrphanCleanupOutcome::Terminated]
    );
    let status = reaper.await.unwrap();
    assert_eq!(status.signal(), Some(libc::SIGKILL));
}

#[tokio::test]
async fn changed_start_time_is_never_signaled() {
    let mut child = ManagedChild::spawn(sleeper()).unwrap();
    let mut identity = child.identity().unwrap();
    identity.started_at_us = Some(identity.started_at_us.unwrap() + 1);
    let outcomes = terminate_orphaned_processes(vec![identity]);
    assert_eq!(outcomes, vec![OrphanCleanupOutcome::IdentityMismatch]);
    let running = child.child.try_wait().unwrap().is_none();
    assert!(running);
    child.terminate_process_tree().await.unwrap();
}

#[tokio::test]
async fn invalid_group_cannot_send_a_broadcast_signal() {
    let mut child = ManagedChild::spawn(sleeper()).unwrap();
    let mut identity = child.identity().unwrap();
    identity.pgid = Some(1);
    assert_eq!(
        signal_group(1, 0).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
    assert_eq!(
        terminate_orphaned_processes(vec![identity]),
        vec![OrphanCleanupOutcome::IdentityMismatch]
    );
    assert!(child.child.try_wait().unwrap().is_none());
    child.terminate_process_tree().await.unwrap();
}

#[tokio::test]
async fn matching_start_time_with_another_process_group_does_not_signal() {
    let mut child = sleeper().kill_on_drop(true).spawn().unwrap();
    let pid = child.id().unwrap();
    let identity = ProcessIdentity {
        pid,
        pgid: Some(pid as i32),
        started_at_us: process_start_time(pid),
    };
    assert!(identity.started_at_us.is_some());
    assert_eq!(
        terminate_orphaned_processes(vec![identity]),
        vec![OrphanCleanupOutcome::IdentityMismatch]
    );
    assert!(child.try_wait().unwrap().is_none());
    child.kill().await.unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn stat_identity_ignores_non_utf8_process_names_and_parentheses() {
    let stat = b"101 (te\xff)st) Z 1 101 102 0 -1 0 1 2 3 4 5 6 7 8 9 10 11 0 12345 42";
    assert_eq!(linux_stat_identity(stat), Some((101, 12345)));
}
