use super::*;
use axum::response::IntoResponse;
use futures_util::StreamExt;
use pivor_core::{TaskState, TaskStreamEvent};

fn update(state: TaskState) -> TaskStreamEvent {
    TaskStreamEvent {
        task_id: "task".into(),
        session_id: "session".into(),
        state,
        updated_at: "2026-12-07T00:00:00Z".into(),
        sequence: None,
    }
}

#[tokio::test]
async fn streams_json_and_closes_on_shutdown() {
    let (sender, inbox) = broadcast::channel(2);
    let stop = CancellationToken::new();
    let response = broadcast_events(inbox, stop.clone()).into_response();
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    let mut body = response.into_body().into_data_stream();
    for state in [TaskState::Running, TaskState::Succeeded] {
        sender.send(update(state)).unwrap();
        let bytes = body.next().await.unwrap().unwrap();
        let json = bytes
            .strip_prefix(b"data: ")
            .unwrap()
            .strip_suffix(b"\n\n")
            .unwrap();
        let event: TaskStreamEvent = serde_json::from_slice(json).unwrap();
        assert_eq!(event.state, state);
        assert_eq!(event.session_id, "session");
    }
    stop.cancel();
    assert!(body.next().await.is_none());
}

#[tokio::test]
async fn closes_a_lagging_subscription_to_trigger_resync() {
    let (sender, inbox) = broadcast::channel(1);
    let response = broadcast_events(inbox, CancellationToken::new()).into_response();
    sender.send(update(TaskState::Running)).unwrap();
    sender.send(update(TaskState::Succeeded)).unwrap();
    assert!(
        response
            .into_body()
            .into_data_stream()
            .next()
            .await
            .is_none()
    );
}
