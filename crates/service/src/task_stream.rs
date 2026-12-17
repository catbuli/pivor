use crate::AppState;
use axum::{
    extract::State,
    response::sse::{Event, KeepAlive, Sse},
};
use futures_util::stream::{Stream, unfold};
use serde::Serialize;
use std::{convert::Infallible, time::Duration};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

pub(super) async fn subscribe(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    broadcast_events(state.manager.subscribe(), state.stop)
}

pub(super) async fn subscribe_logs(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    broadcast_events(state.log.subscribe(), state.stop)
}

fn broadcast_events<T: Serialize + Clone + Send + 'static>(
    inbox: broadcast::Receiver<T>,
    stop: CancellationToken,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let events = unfold((inbox, stop), |(mut inbox, stop)| async {
        let update = tokio::select! {
            biased;
            _ = stop.cancelled() => return None,
            update = inbox.recv() => update.ok()?,
        };
        let event = Event::default().json_data(update).ok()?;
        Some((Ok(event), (inbox, stop)))
    });
    Sse::new(events).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .event(Event::default().event("heartbeat").data("")),
    )
}

#[cfg(test)]
mod tests;
