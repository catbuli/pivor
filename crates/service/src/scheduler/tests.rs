use super::*;

fn task(id: &str, cwd: &str, permission: PermissionMode) -> ScheduledTask {
    ScheduledTask {
        id: id.into(),
        cwd: PathBuf::from(cwd),
        permission,
    }
}

#[test]
fn respects_directory_boundaries_and_does_not_starve_waiting_writers() {
    let mut scheduler = Scheduler {
        limit: 4,
        ..Default::default()
    };
    scheduler.enqueue(task("reader", "/project", PermissionMode::ReadOnly));
    assert!(scheduler.acquire("reader"));
    scheduler.enqueue(task("writer", "/project/child", PermissionMode::AllowEdits));
    scheduler.enqueue(task("later-reader", "/project", PermissionMode::ReadOnly));
    scheduler.enqueue(task("other", "/project-other", PermissionMode::AllowEdits));
    assert!(!scheduler.acquire("writer"));
    assert!(!scheduler.acquire("later-reader"));
    assert!(scheduler.acquire("other"));
    scheduler.release("reader");
    assert!(scheduler.acquire("writer"));
    assert!(!scheduler.acquire("later-reader"));
    scheduler.release("writer");
    assert!(scheduler.acquire("later-reader"));
}

#[test]
fn concurrent_directory_writes_respect_the_concurrency_limit() {
    let mut scheduler = Scheduler {
        limit: 3,
        allow_concurrent_directory_writes: true,
        ..Default::default()
    };
    for (id, cwd) in [
        ("first", "/project"),
        ("same", "/project"),
        ("child", "/project/child"),
        ("next", "/project"),
    ] {
        scheduler.enqueue(task(id, cwd, PermissionMode::AllowEdits));
    }
    assert!(scheduler.acquire("first"));
    assert!(scheduler.acquire("same"));
    assert!(scheduler.acquire("child"));
    assert!(!scheduler.acquire("next"));
    scheduler.release("first");
    assert!(scheduler.acquire("next"));
}

#[test]
fn toggling_directory_write_protection_applies_to_queued_tasks() {
    let mut scheduler = Scheduler {
        limit: 3,
        ..Default::default()
    };
    for id in ["first", "second", "third"] {
        scheduler.enqueue(task(id, "/project", PermissionMode::AllowEdits));
    }
    assert!(scheduler.acquire("first"));
    assert!(!scheduler.acquire("second"));
    scheduler.allow_concurrent_directory_writes = true;
    assert!(scheduler.acquire("second"));
    scheduler.allow_concurrent_directory_writes = false;
    assert!(!scheduler.acquire("third"));
    scheduler.release("first");
    assert!(!scheduler.acquire("third"));
    scheduler.release("second");
    assert!(scheduler.acquire("third"));
}

#[test]
fn lowering_limit_waits_for_running_tasks_and_cancellation_unblocks_waiters() {
    let mut scheduler = Scheduler {
        limit: 2,
        ..Default::default()
    };
    for id in ["first", "second", "third"] {
        scheduler.enqueue(task(id, "/project", PermissionMode::ReadOnly));
    }
    assert!(scheduler.acquire("first"));
    assert!(scheduler.acquire("second"));
    scheduler.limit = 1;
    scheduler.release("first");
    assert!(!scheduler.acquire("third"));
    scheduler.release("second");
    assert!(scheduler.acquire("third"));
    scheduler.enqueue(task("writer", "/project", PermissionMode::AllowEdits));
    scheduler.enqueue(task("reader", "/project", PermissionMode::ReadOnly));
    scheduler.release("writer");
    scheduler.limit = 2;
    assert!(scheduler.acquire("reader"));
}
