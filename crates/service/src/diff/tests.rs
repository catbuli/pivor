use super::*;
use std::fs;

fn task(path: &Path) -> TaskRecord {
    serde_json::from_value(serde_json::json!({
        "id": "diff-fixture", "cli_id": "codex", "cwd": path,
        "prompt": "test", "state": "succeeded", "created_at": "", "updated_at": "",
        "output": "", "output_truncated": false, "events": []
    }))
    .unwrap()
}

fn commit(git: &Git<'_>) {
    git.output(["add", "--all"]).unwrap();
    git.output([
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
    ])
    .unwrap();
}

fn repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    Git::new(dir.path()).output(["init", "-q"]).unwrap();
    dir
}

#[test]
fn reads_tracked_and_untracked_changes_from_repository_root() {
    let dir = repository();
    let root = dir.path();
    let git = Git::new(root);
    fs::write(root.join("tracked.txt"), "before\n").unwrap();
    fs::write(root.join("deleted.txt"), "gone\n").unwrap();
    fs::write(root.join(".gitignore"), "ignored.txt\n").unwrap();
    commit(&git);

    let subdir = root.join("Café");
    fs::create_dir(&subdir).unwrap();
    fs::write(root.join("tracked.txt"), "after\nextra\n").unwrap();
    fs::remove_file(root.join("deleted.txt")).unwrap();
    fs::write(root.join("staged.txt"), "staged\n").unwrap();
    git.output(["add", "staged.txt"]).unwrap();
    fs::write(subdir.join("New file.txt"), "new\n").unwrap();
    fs::write(root.join("ignored.txt"), "ignored\n").unwrap();

    let summary = collect_task_diff(&task(&subdir));
    assert!(summary.available, "{:?}", summary.detail);
    assert_eq!(
        summary.detail.as_deref(),
        Some("Showing changes in the current workspace relative to HEAD")
    );
    assert!(summary.branch.is_some());
    let files: Vec<_> = summary
        .files
        .iter()
        .map(|file| {
            (
                file.path.as_str(),
                file.status.as_str(),
                file.additions,
                file.deletions,
            )
        })
        .collect();
    assert!(files.contains(&("tracked.txt", "M", 2, 1)));
    assert!(files.contains(&("deleted.txt", "D", 0, 1)));
    assert!(files.contains(&("staged.txt", "A", 1, 0)));
    assert!(files.contains(&("Café/New file.txt", "?", 1, 0)));
    assert_eq!(files.len(), 4);
    assert!(summary.diff.contains("-before\n+after\n+extra\n"));
    assert!(summary.diff.contains("+new\n"));
    assert!(!summary.truncated);
}

#[test]
fn truncates_preview_at_utf8_boundary_and_preserves_full_counts() {
    let dir = repository();
    fs::write(
        dir.path().join("large.txt"),
        "€✓\n".repeat(MAX_OUTPUT_BYTES),
    )
    .unwrap();
    let summary = collect_task_diff(&task(dir.path()));
    assert!(summary.available, "{:?}", summary.detail);
    assert!(summary.truncated);
    assert!((MAX_OUTPUT_BYTES - 3..=MAX_OUTPUT_BYTES).contains(&summary.diff.len()));
    assert!(!summary.diff.contains(char::REPLACEMENT_CHARACTER));
    assert_eq!(summary.files[0].additions, MAX_OUTPUT_BYTES as u32);
}

#[test]
fn handles_unborn_repository_and_missing_directories() {
    let dir = repository();
    fs::write(dir.path().join("first"), "first\n").unwrap();
    let git = Git::new(dir.path());
    git.output(["add", "first"]).unwrap();
    let summary = collect_task_diff(&task(dir.path()));
    assert!(summary.available, "{:?}", summary.detail);
    assert!(summary.diff.contains("+first\n"));
    assert_eq!(summary.files[0].status, "A");

    let other = tempfile::tempdir().unwrap();
    let summary = collect_task_diff(&task(other.path()));
    assert!(!summary.available);
    assert!(
        summary
            .detail
            .unwrap()
            .contains("not in an accessible Git repository")
    );

    let mut record = task(dir.path());
    record.worktree_path = Some(other.path().join("missing").to_string_lossy().into_owned());
    let summary = collect_task_diff(&record);
    assert!(!summary.available);
    assert!(summary.detail.unwrap().contains("worktree was removed"));
}

#[test]
fn ignores_repository_clean_filters_when_reading_diff() {
    let dir = repository();
    let git = Git::new(dir.path());
    fs::write(dir.path().join("tracked.txt"), "before\n").unwrap();
    fs::write(dir.path().join(".gitattributes"), "*.txt filter=fixture\n").unwrap();
    commit(&git);
    git.output(["config", "filter.fixture.clean", "exit 1"])
        .unwrap();
    git.output(["config", "filter.fixture.required", "true"])
        .unwrap();
    fs::write(dir.path().join("tracked.txt"), "updated\n").unwrap();

    let summary = collect_task_diff(&task(dir.path()));
    assert!(summary.available, "{:?}", summary.detail);
    assert!(summary.diff.contains("-before\n+updated\n"));
}

#[test]
fn shows_committed_changes_in_a_clean_worktree() {
    let dir = repository();
    let git = Git::new(dir.path());
    fs::write(dir.path().join("tracked.txt"), "base\n").unwrap();
    commit(&git);
    let parent = tempfile::tempdir().unwrap();
    let worktree = parent.path().join("linked tree");
    output(
        git.command()
            .args(["worktree", "add", "-qb", "pivor-test"])
            .arg(&worktree),
        false,
    )
    .unwrap();
    fs::write(worktree.join("tracked.txt"), "committed\n").unwrap();
    commit(&Git::new(&worktree));

    let mut record = task(dir.path());
    record.worktree_path = Some(
        worktree
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
    );
    let summary = collect_task_diff(&record);
    assert!(summary.available, "{:?}", summary.detail);
    assert_eq!(summary.branch.as_deref(), Some("pivor-test"));
    assert!(summary.detail.unwrap().contains("committed changes"));
    assert!(summary.diff.contains("-base\n+committed\n"));
}
