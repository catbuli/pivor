use super::*;
use serde_json::json;
use std::io::Write;

const THREAD: &str = "019b4b10-3c39-7000-8000-000000000000";
const OLD: &str = "2026-12-13T00:00:00Z";
const CURRENT: &str = "2026-12-14T00:00:00Z";

fn rollout_path(sessions: &Path) -> PathBuf {
    let day = sessions.join("2026/12/14");
    fs::create_dir_all(&day).unwrap();
    day.join(format!("rollout-2026-12-14T00-00-00-{THREAD}.jsonl"))
}

fn turn_context(timestamp: &str, payload: Value) -> Value {
    json!({"type":"turn_context","timestamp":timestamp,"payload":payload})
}

fn started_at() -> i64 {
    DateTime::parse_from_rfc3339(CURRENT)
        .unwrap()
        .timestamp_millis()
}

#[tokio::test]
async fn watches_for_current_turn_and_reads_latest_settings() {
    let dir = tempfile::tempdir().unwrap();
    let sessions = dir.path().join("sessions");
    let path = rollout_path(&sessions);
    let mut file = File::create(&path).unwrap();
    writeln!(
        file,
        "{}",
        turn_context(OLD, json!({"model":"old","effort":"low"}))
    )
    .unwrap();
    let lookup = RolloutLookup {
        sessions,
        started_at: started_at(),
    };
    assert!(lookup.read(THREAD).await.is_none());
    assert!(lookup.watch("../other").is_none());
    let mut updates = lookup.watch(THREAD).unwrap();
    writeln!(
        file,
        "{}",
        turn_context(CURRENT, json!({"model":" first ","effort":"medium"}))
    )
    .unwrap();
    let settings = tokio::time::timeout(Duration::from_secs(3), updates.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settings.model.as_deref(), Some("first"));
    assert_eq!(settings.reasoning_effort.as_deref(), Some("medium"));
    writeln!(file, "invalid json").unwrap();
    writeln!(
        file,
        "{}",
        turn_context(
            CURRENT,
            json!({
                "model":"latest",
                "effort":" ",
                "collaboration_mode":{"settings":{"reasoning_effort":"high"}},
                "reasoning_effort":"low"
            })
        )
    )
    .unwrap();
    let settings = lookup.read(THREAD).await.unwrap();
    assert_eq!(settings.model.as_deref(), Some("latest"));
    assert_eq!(settings.reasoning_effort.as_deref(), Some("high"));
}

#[test]
fn scans_bounded_windows_in_large_rollouts() {
    let dir = tempfile::tempdir().unwrap();
    let path = rollout_path(dir.path());
    let mut file = File::create(&path).unwrap();
    writeln!(
        file,
        "{}",
        turn_context(CURRENT, json!({"model":"initial","effort":"low"}))
    )
    .unwrap();
    file.seek(SeekFrom::Start(3 * MAX_WINDOW_BYTES)).unwrap();
    writeln!(
        file,
        "\n{}",
        turn_context(CURRENT, json!({"model":"latest","reasoning_effort":"high"}))
    )
    .unwrap();
    let settings = read_rollout(dir.path(), &path, started_at()).unwrap();
    assert_eq!(settings.model.as_deref(), Some("latest"));
    assert_eq!(settings.reasoning_effort.as_deref(), Some("high"));
}

#[cfg(unix)]
#[test]
fn refuses_rollouts_outside_sessions_and_matches_exact_ids() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let sessions = dir.path().join("sessions");
    let path = rollout_path(&sessions);
    let outside = dir.path().join("outside.jsonl");
    fs::write(
        &outside,
        turn_context(CURRENT, json!({"model":"outside"})).to_string(),
    )
    .unwrap();
    symlink(&outside, &path).unwrap();
    fs::write(
        path.with_file_name(format!("rollout-other-{THREAD}0.jsonl")),
        "{}",
    )
    .unwrap();
    assert!(find_rollout(&sessions, Uuid::parse_str(THREAD).unwrap()).is_none());
    assert!(read_rollout(&sessions, &path, started_at()).is_none());
}
