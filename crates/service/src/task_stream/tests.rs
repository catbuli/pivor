use super::*;
use axum::response::IntoResponse;
use futures_util::StreamExt;
use pivor_core::{
    CliId, ContextSummaryStatus, QueueWaitReason, TaskKind, TaskState, TaskStreamEvent,
    TaskStreamNotice,
};

fn update(state: TaskState) -> TaskStreamEvent {
    TaskStreamEvent {
        task_id: "task".into(),
        session_id: "session".into(),
        kind: TaskKind::Standard,
        state,
        updated_at: "2026-12-07T00:00:00Z".into(),
        sequence: None,
        summary_status: None,
        queue_wait_reason: None,
        notice: None,
    }
}

#[test]
fn summary_metadata_round_trips_and_legacy_events_default_to_standard() {
    let legacy: TaskStreamEvent = serde_json::from_value(serde_json::json!({
        "task_id": "task", "session_id": "session", "state": "queued",
        "updated_at": "2026-12-07T00:00:00Z", "sequence": null
    }))
    .unwrap();
    assert_eq!(legacy.kind, TaskKind::Standard);
    assert!(legacy.summary_status.is_none());
    assert!(legacy.queue_wait_reason.is_none());
    let event = TaskStreamEvent {
        kind: TaskKind::ContextSummary,
        summary_status: Some(ContextSummaryStatus::Pending),
        queue_wait_reason: Some(QueueWaitReason::ContextSummary),
        ..legacy
    };
    let round_trip: TaskStreamEvent =
        serde_json::from_value(serde_json::to_value(event).unwrap()).unwrap();
    assert_eq!(round_trip.kind, TaskKind::ContextSummary);
    assert_eq!(
        round_trip.summary_status,
        Some(ContextSummaryStatus::Pending)
    );
    assert_eq!(
        round_trip.queue_wait_reason,
        Some(QueueWaitReason::ContextSummary)
    );
}

#[tokio::test]
async fn streams_json_and_closes_on_shutdown() {
    let (sender, inbox) = broadcast::channel(2);
    let stop = CancellationToken::new();
    let response = broadcast_events(inbox, stop.clone()).into_response();
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    let mut body = response.into_body().into_data_stream();
    for state in [TaskState::Running, TaskState::Succeeded] {
        let mut update = update(state);
        if state == TaskState::Running {
            update.notice = Some(TaskStreamNotice::Inactivity {
                cli_id: CliId::Antigravity,
                inactive_secs: 300,
            });
        }
        sender.send(update).unwrap();
        let bytes = body.next().await.unwrap().unwrap();
        let json = bytes
            .strip_prefix(b"data: ")
            .unwrap()
            .strip_suffix(b"\n\n")
            .unwrap();
        let event: TaskStreamEvent = serde_json::from_slice(json).unwrap();
        assert_eq!(event.state, state);
        assert_eq!(event.session_id, "session");
        if state == TaskState::Running {
            assert!(matches!(
                event.notice,
                Some(TaskStreamNotice::Inactivity {
                    cli_id: CliId::Antigravity,
                    inactive_secs: 300
                })
            ));
        } else {
            assert!(!std::str::from_utf8(json).unwrap().contains("notice"));
            assert!(event.notice.is_none());
        }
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
