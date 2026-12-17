use crate::git::Git;
use pivor_core::{CleanupWorktreeRequest, TaskRecord};

use super::*;
use crate::{manager::TaskManager, service_log::ServiceLog, storage::Store};
use pivor_core::{
    CleanupHistoryRequest, GetSessionRequest, PreviewHistoryCleanupRequest, TaskKind, TaskState,
};
use std::process::Stdio;
use std::sync::Arc;

const SESSION_ID: &str = "9fee5fab-0233-4e7f-9d89-f046baa9f17e";

struct Fixture {
    _temp: tempfile::TempDir,
    repository: PathBuf,
    data: PathBuf,
    tree: PreparedWorktree,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let repository = root.join("repo with spaces");
        let data = root.join("data with spaces");
        fs::create_dir(&repository).unwrap();
        run_git(&repository, &["init", "-q", "-b", "main"]);
        run_git(&repository, &["config", "core.autocrlf", "false"]);
        fs::write(repository.join("file.txt"), "initial\n").unwrap();
        commit(&repository);
        let tree = prepare_worktree(&data, SESSION_ID, &repository).unwrap();
        Self {
            _temp: temp,
            repository,
            data,
            tree,
        }
    }

    fn record(&self, id: &str, state: TaskState) -> TaskRecord {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "session_id": SESSION_ID,
            "cli_id": "codex",
            "cwd": self.repository,
            "worktree_path": self.tree.worktree_root,
            "worktree_branch": self.tree.branch,
            "prompt": "test",
            "state": state,
            "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:00:00Z",
            "output": "fixture",
            "output_truncated": false,
            "events": []
        }))
        .unwrap()
    }

    async fn manager(&self) -> (Store, TaskManager) {
        let store = Store::open(&self.data.join("pivor.sqlite3")).await.unwrap();
        let manager = TaskManager::new(
            store.clone(),
            self.data.clone(),
            Arc::new(ServiceLog::new(self.data.clone())),
            pivor_core::ServiceOrigin::Cli,
        );
        (store, manager)
    }
}

fn run_git(cwd: &Path, args: &[&str]) {
    let output = Git::new(cwd)
        .command()
        .args(args)
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn commit(cwd: &Path) {
    run_git(cwd, &["add", "--all"]);
    run_git(
        cwd,
        &[
            "-c",
            "user.email=pivor@example.test",
            "-c",
            "user.name=Pivor",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=.git/no-hooks",
            "commit",
            "-qm",
            "fixture",
        ],
    );
}

#[test]
fn prepares_resolves_and_discards_a_worktree_from_a_subdirectory() {
    let fixture = Fixture::new();
    let cwd = fixture.repository.join("项目 with spaces");
    fs::create_dir(&cwd).unwrap();
    fs::write(cwd.join("nested.txt"), "nested\n").unwrap();
    commit(&fixture.repository);

    let session_id = "5d1c2100-7486-46f9-a977-551536939db8";
    let tree = prepare_worktree(&fixture.data, session_id, &cwd).unwrap();
    assert_eq!(tree.original_root, fixture.repository);
    assert_eq!(
        tree.execution_cwd,
        tree.worktree_root.join("项目 with spaces")
    );
    assert_eq!(
        fs::read_to_string(tree.execution_cwd.join("nested.txt")).unwrap(),
        "nested\n"
    );
    let resolved = resolve_existing_worktree(tree.worktree_root.to_str().unwrap(), &cwd).unwrap();
    assert_eq!(
        resolved,
        (tree.execution_cwd.clone(), fixture.repository.clone())
    );

    let path = tree.worktree_root.clone();
    let branch = format!("refs/heads/{}", tree.branch);
    discard_worktree(&fixture.data, tree, &cwd);
    assert!(!path.exists());
    assert!(
        Git::new(&fixture.repository)
            .reference(["rev-parse", "--verify", &branch])
            .is_none()
    );
    assert!(cwd.join("nested.txt").exists());
    assert!(fixture.tree.worktree_root.exists());
}

#[test]
fn status_compares_with_main_worktree_and_handles_detached_head() {
    let fixture = Fixture::new();
    let mut task = fixture.record(SESSION_ID, TaskState::Succeeded);
    let source = fixture.data.join("source");
    assert!(
        Git::new(&fixture.repository)
            .command()
            .args(["worktree", "add", "-qb", "source"])
            .arg(dunce::simplified(&source))
            .status()
            .unwrap()
            .success()
    );
    task.cwd = source.to_string_lossy().into_owned();
    let worktree = SessionWorktree::open(&fixture.data, &task).unwrap();
    let initial = worktree.status(false).unwrap();
    assert_eq!(Path::new(&initial.main_cwd), fixture.repository);
    assert_eq!(initial.main_head, "main");
    assert!(initial.exists);
    assert_eq!(
        initial.branch.as_deref(),
        Some(fixture.tree.branch.as_str())
    );
    assert_eq!(initial.ahead_commits, Some(0));
    assert!(!initial.uncommitted_changes);

    fs::write(fixture.tree.worktree_root.join("file.txt"), "changed\n").unwrap();
    let dirty = worktree.status(false).unwrap();
    assert!(dirty.uncommitted_changes);
    assert_eq!(dirty.ahead_commits, Some(0));
    assert!(dirty.merge_hint.is_some());
    assert!(dirty.merge_command.is_none());

    commit(&fixture.tree.worktree_root);
    let committed = worktree.status(false).unwrap();
    assert_eq!(committed.ahead_commits, Some(1));
    assert!(!committed.uncommitted_changes);
    assert_eq!(
        committed.merge_command,
        Some(format!("git merge -- refs/heads/{}", fixture.tree.branch))
    );
    run_git(&fixture.repository, &["checkout", "--detach", "-q"]);
    let detached = worktree.status(false).unwrap();
    assert!(detached.main_head.contains("detached"));
    assert_eq!(detached.ahead_commits, Some(1));
    assert!(detached.merge_command.is_none());
}

#[tokio::test]
async fn any_active_round_blocks_cleanup_even_with_force() {
    let fixture = Fixture::new();
    let (store, manager) = fixture.manager().await;
    let mut first = fixture.record(SESSION_ID, TaskState::Queued);
    store
        .insert(first.clone(), None, "{}".into())
        .await
        .unwrap();
    store
        .insert(
            fixture.record("latest-round", TaskState::Succeeded),
            None,
            "{}".into(),
        )
        .await
        .unwrap();
    #[derive(serde::Deserialize)]
    struct Case {
        state: TaskState,
        active: bool,
    }
    let cases: Vec<Case> = serde_json::from_str(include_str!(
        "../../../core/tests/fixtures/task-states.json"
    ))
    .unwrap();
    for case in cases.into_iter().filter(|case| case.active) {
        first.state = case.state;
        store.save_task(first.clone()).await.unwrap();
        assert!(
            manager
                .session_worktree(SESSION_ID.into())
                .await
                .unwrap()
                .cleanup_blocked
                .is_some()
        );
        let error = manager
            .cleanup_session_worktree(
                SESSION_ID.into(),
                CleanupWorktreeRequest {
                    force: Some(true),
                    delete_branch: Some(true),
                },
            )
            .await
            .unwrap_err();
        assert_eq!(error.code, "session_busy");
        assert!(fixture.tree.worktree_root.exists());
    }
}

#[tokio::test]
async fn dirty_cleanup_requires_force_and_preserves_history() {
    let fixture = Fixture::new();
    let (store, manager) = fixture.manager().await;
    store
        .insert(
            fixture.record(SESSION_ID, TaskState::Succeeded),
            None,
            "{}".into(),
        )
        .await
        .unwrap();
    fs::write(fixture.tree.worktree_root.join("untracked.txt"), "keep\n").unwrap();
    let error = manager
        .cleanup_session_worktree(SESSION_ID.into(), CleanupWorktreeRequest::default())
        .await
        .unwrap_err();
    assert_eq!(error.code, "worktree_dirty");
    assert!(fixture.tree.worktree_root.join("untracked.txt").exists());
    manager
        .cleanup_session_worktree(
            SESSION_ID.into(),
            CleanupWorktreeRequest {
                force: Some(true),
                delete_branch: None,
            },
        )
        .await
        .unwrap();
    let cleaned = manager.session_worktree(SESSION_ID.into()).await.unwrap();
    assert!(!cleaned.exists);
    assert_eq!(cleaned.ahead_commits, Some(0));
    let session = manager
        .session(
            GetSessionRequest {
                session_id: SESSION_ID.into(),
                cursor: None,
                limit: None,
            },
            TaskKind::Standard,
        )
        .await
        .unwrap();
    assert_eq!(session.tasks.len(), 1);
    assert_eq!(manager.task(SESSION_ID).await.unwrap().output, "fixture");
    assert!(fixture.repository.join("file.txt").exists());
}

#[tokio::test]
async fn manual_history_cleanup_keeps_dirty_worktree_history_until_explicit_cleanup() {
    let fixture = Fixture::new();
    let (store, manager) = fixture.manager().await;
    let latest_id = "5d1c2100-7486-46f9-a977-551536939db8";
    for id in [SESSION_ID, latest_id] {
        store
            .insert(fixture.record(id, TaskState::Succeeded), None, "{}".into())
            .await
            .unwrap();
    }
    let file = fixture.tree.worktree_root.join("untracked.txt");
    fs::write(&file, "keep\n").unwrap();
    let logs = fixture.data.join("logs");
    fs::create_dir(&logs).unwrap();
    let log = logs.join(format!("{latest_id}.jsonl"));
    fs::write(&log, "{}\n").unwrap();

    let request = PreviewHistoryCleanupRequest { older_than_days: 0 };
    let preview = manager
        .preview_history_cleanup(request.clone())
        .await
        .unwrap();
    assert_eq!(preview.skipped_worktree_sessions, 1);
    assert_eq!(
        (preview.session_count, preview.task_count, preview.log_count),
        (0, 0, 0)
    );
    let result = manager
        .cleanup_history(CleanupHistoryRequest {
            before: preview.before,
        })
        .await
        .unwrap();
    assert_eq!(result.skipped_worktree_sessions, 1);
    assert_eq!(
        (
            result.removed_sessions,
            result.removed_tasks,
            result.removed_logs
        ),
        (0, 0, 0)
    );
    assert_eq!(store.history_counts().await.unwrap(), (2, 1));
    assert_eq!(
        manager
            .task(latest_id)
            .await
            .unwrap()
            .worktree_path
            .as_deref(),
        fixture.tree.worktree_root.to_str()
    );
    assert!(
        manager
            .session_worktree(SESSION_ID.into())
            .await
            .unwrap()
            .uncommitted_changes
    );
    assert_eq!(fs::read_to_string(file).unwrap(), "keep\n");
    assert_eq!(fs::read_to_string(&log).unwrap(), "{}\n");

    manager
        .cleanup_session_worktree(
            SESSION_ID.into(),
            CleanupWorktreeRequest {
                force: Some(true),
                delete_branch: None,
            },
        )
        .await
        .unwrap();
    let preview = manager.preview_history_cleanup(request).await.unwrap();
    assert_eq!(preview.skipped_worktree_sessions, 0);
    assert_eq!(
        (preview.session_count, preview.task_count, preview.log_count),
        (1, 2, 1)
    );
    let result = manager
        .cleanup_history(CleanupHistoryRequest {
            before: preview.before,
        })
        .await
        .unwrap();
    assert_eq!(result.skipped_worktree_sessions, 0);
    assert_eq!(
        (
            result.removed_sessions,
            result.removed_tasks,
            result.removed_logs
        ),
        (1, 2, 1)
    );
    assert_eq!(store.history_counts().await.unwrap(), (0, 0));
    assert!(!log.exists());
    assert!(!fixture.tree.worktree_root.exists());
}

#[tokio::test]
async fn scheduled_history_cleanup_keeps_existing_worktree_and_removes_plain_session() {
    let fixture = Fixture::new();
    let (store, manager) = fixture.manager().await;
    let plain_id = "5d1c2100-7486-46f9-a977-551536939db8";
    let mut plain = fixture.record(plain_id, TaskState::Succeeded);
    plain.session_id = plain_id.into();
    plain.worktree_path = None;
    plain.worktree_branch = None;
    let date = (chrono::Utc::now() - chrono::Duration::days(2)).to_rfc3339();
    let mut managed = fixture.record(SESSION_ID, TaskState::Succeeded);
    managed.finished_at = Some(date.clone());
    plain.finished_at = Some(date);
    for task in [managed, plain] {
        store.insert(task, None, "{}".into()).await.unwrap();
    }
    fs::create_dir(fixture.data.join("logs")).unwrap();
    let mut settings = manager.settings().await.unwrap();
    settings.history_retention_days = Some(1);
    manager.save_settings(settings).await.unwrap();

    manager.cleanup_retained_history().await.unwrap();

    assert_eq!(store.history_counts().await.unwrap(), (1, 1));
    assert_eq!(manager.task(SESSION_ID).await.unwrap().output, "fixture");
    assert_eq!(
        manager.task(plain_id).await.unwrap_err().code,
        "task_not_found"
    );
    assert_eq!(
        fs::read_to_string(fixture.tree.worktree_root.join("file.txt")).unwrap(),
        "initial\n"
    );
}

#[test]
fn deletes_only_managed_branches_and_protects_unmerged_commits() {
    let fixture = Fixture::new();
    let mut task = fixture.record(SESSION_ID, TaskState::Succeeded);
    task.worktree_branch = Some("main".into());
    let request = |force| CleanupWorktreeRequest {
        force: Some(force),
        delete_branch: Some(true),
    };
    let error = SessionWorktree::open(&fixture.data, &task)
        .unwrap()
        .cleanup(request(true))
        .unwrap_err();
    assert_eq!(error.code, "invalid_worktree_branch");
    assert!(fixture.tree.worktree_root.exists());
    task.worktree_branch = Some(fixture.tree.branch.clone());
    let worktree = SessionWorktree::open(&fixture.data, &task).unwrap();
    fs::write(fixture.tree.worktree_root.join("file.txt"), "unmerged\n").unwrap();
    commit(&fixture.tree.worktree_root);
    let error = worktree.cleanup(request(false)).unwrap_err();
    assert_eq!(error.code, "worktree_unmerged");
    assert!(fixture.tree.worktree_root.exists());
    worktree.cleanup(request(true)).unwrap();
    let cleaned = SessionWorktree::open(&fixture.data, &task)
        .unwrap()
        .status(false)
        .unwrap();
    assert!(!cleaned.exists);
    assert!(!cleaned.can_delete_branch);
    assert_eq!(cleaned.ahead_commits, None);
}

#[test]
fn clean_worktree_and_merged_branch_can_be_removed_without_force() {
    let fixture = Fixture::new();
    let task = fixture.record(SESSION_ID, TaskState::Succeeded);
    let worktree = SessionWorktree::open(&fixture.data, &task).unwrap();
    fs::write(fixture.tree.worktree_root.join("file.txt"), "merge me\n").unwrap();
    commit(&fixture.tree.worktree_root);
    run_git(
        &fixture.repository,
        &["merge", "--ff-only", &fixture.tree.branch],
    );
    worktree
        .cleanup(CleanupWorktreeRequest {
            delete_branch: Some(true),
            force: None,
        })
        .unwrap();
    let cleaned = SessionWorktree::open(&fixture.data, &task)
        .unwrap()
        .status(false)
        .unwrap();
    assert!(!cleaned.exists);
    assert!(!cleaned.can_delete_branch);
    assert_eq!(
        fs::read_to_string(fixture.repository.join("file.txt")).unwrap(),
        "merge me\n"
    );
}

#[test]
fn rejects_paths_outside_the_session_directory() {
    let fixture = Fixture::new();
    let mut task = fixture.record(SESSION_ID, TaskState::Succeeded);
    for path in [
        fixture.repository.clone(),
        fixture.data.join("worktrees").join("other-session"),
        fixture.data.join("worktrees").join("..").join(SESSION_ID),
    ] {
        task.worktree_path = Some(path.to_string_lossy().into_owned());
        assert!(
            matches!(SessionWorktree::open(&fixture.data, &task), Err(error) if error.code == "invalid_worktree")
        );
    }
    assert!(fixture.tree.worktree_root.exists());
    assert!(fixture.repository.exists());
}

#[cfg(unix)]
#[test]
fn rejects_symlinks_at_the_worktree_and_managed_root() {
    use std::os::unix::fs::symlink;

    let fixture = Fixture::new();
    let task = fixture.record(SESSION_ID, TaskState::Succeeded);
    let path = &fixture.tree.worktree_root;
    let moved = fixture.data.join("moved");
    fs::rename(path, &moved).unwrap();
    symlink(&moved, path).unwrap();
    assert!(
        matches!(SessionWorktree::open(&fixture.data, &task), Err(error) if error.code == "invalid_worktree")
    );
    fs::remove_file(path).unwrap();
    fs::rename(&moved, path).unwrap();

    let root = fixture.data.join("worktrees");
    fs::rename(&root, &moved).unwrap();
    symlink(&moved, &root).unwrap();
    assert!(
        matches!(SessionWorktree::open(&fixture.data, &task), Err(error) if error.code == "invalid_worktree")
    );
    assert!(moved.join(SESSION_ID).join("file.txt").exists());
}
