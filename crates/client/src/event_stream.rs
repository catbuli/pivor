use crate::{ServiceClient, api_url};
use futures_util::StreamExt;
use pivor_core::{ApiError, ServiceLogEntry, TaskStreamEvent, routes};
use serde::de::DeserializeOwned;
use sse_stream::SseStream;
use std::time::Duration;

impl ServiceClient {
    pub async fn watch_task_events(
        &self,
        on_connected: impl FnOnce(),
        on_event: impl FnMut(TaskStreamEvent),
    ) -> Result<(), ApiError> {
        self.watch_events(routes::TASKS_STREAM, "Task", on_connected, on_event)
            .await
    }

    pub async fn watch_service_logs(
        &self,
        on_connected: impl FnOnce(),
        on_event: impl FnMut(ServiceLogEntry),
    ) -> Result<(), ApiError> {
        self.watch_events(routes::LOGS_STREAM, "Service log", on_connected, on_event)
            .await
    }

    async fn watch_events<T: DeserializeOwned>(
        &self,
        route: &str,
        label: &str,
        on_connected: impl FnOnce(),
        mut on_event: impl FnMut(T),
    ) -> Result<(), ApiError> {
        let discovery = self.current_discovery().await?;
        let disconnected = || {
            ApiError::new(
                "service_unavailable",
                format!("{label} stream disconnected"),
            )
        };
        let response = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .read_timeout(Duration::from_secs(35))
            .build()
            .map_err(|_| disconnected())?
            .get(api_url(&discovery.endpoint, route).map_err(|_| disconnected())?)
            .bearer_auth(discovery.token)
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .send()
            .await
            .map_err(|_| disconnected())?;
        if !response.status().is_success()
            || response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                != Some("text/event-stream")
        {
            return Err(disconnected());
        }
        on_connected();
        let mut stream = SseStream::from_bytes_stream(response.bytes_stream());
        while let Some(event) = stream.next().await {
            let event = event.map_err(|_| disconnected())?;
            if event.is_message()
                && let Some(data) = event.data
            {
                on_event(serde_json::from_str(&data).map_err(|_| {
                    ApiError::new("invalid_response", format!("Invalid {label} event format"))
                })?);
            }
        }
        Ok(())
    }
}
