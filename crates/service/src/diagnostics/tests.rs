use super::*;
use serde_json::json;

#[tokio::test]
async fn missing_bridge_records_failure() {
    let check = protocol_check(json!({"command":"/pivor-missing-bridge", "args":[]})).await;
    assert!(!check.passed);
    assert!(check.detail.starts_with("Could not start the MCP bridge"));
    assert!(!check.checked_at.is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn stalled_bridge_is_bounded_and_reaped() {
    let started = std::time::Instant::now();
    let result = probe(
        &json!({"command":"/bin/sleep", "args":["30"]}),
        Duration::from_millis(50),
    )
    .await;
    assert!(result.unwrap_err().contains("check timed out"));
    assert!(started.elapsed() < Duration::from_secs(2));
}
