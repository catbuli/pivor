use crate::AppState;
use axum::{
    extract::State,
    response::sse::{Event, Sse},
};
use futures_util::Stream;
use pivor_client::app_log;
use pivor_core::{ServiceLogEntry, ServiceLogLevel};
use std::{
    convert::Infallible,
    io::{self, Write},
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::{sync::broadcast, task::JoinHandle};

tokio::task_local! {
    pub(crate) static CURRENT: Arc<ServiceLog>;
}

pub(crate) struct ServiceLog {
    data_dir: PathBuf,
    stderr: bool,
    next_id: Mutex<u64>,
    updates: broadcast::Sender<ServiceLogEntry>,
}

impl ServiceLog {
    pub(crate) fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            stderr: std::env::var_os("PIVOR_SERVICE_DETACHED").is_none(),
            next_id: Mutex::new(1),
            updates: broadcast::channel(256).0,
        }
    }

    pub(crate) fn record(
        &self,
        level: ServiceLogLevel,
        target: &'static str,
        message: &'static str,
        detail: Option<String>,
    ) {
        let mut next_id = self
            .next_id
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let entry = ServiceLogEntry {
            id: *next_id,
            timestamp: crate::now(),
            level,
            target: target.into(),
            message: bounded(message.into(), 512),
            detail: detail.map(|detail| bounded(detail, 2048)),
        };
        *next_id += 1;
        if self.stderr {
            print_stderr(level, target, &entry.message, entry.detail.as_deref());
        }
        if let Err(error) = app_log::append(
            &self.data_dir,
            level,
            target,
            &entry.message,
            entry.detail.as_deref(),
        ) {
            print_stderr(
                ServiceLogLevel::Error,
                "service/lifecycle",
                "Could not write to the application log",
                Some(&io_detail(&error)),
            );
        }
        let _ = self.updates.send(entry);
    }
}

fn bounded(mut text: String, limit: usize) -> String {
    text.truncate(text.floor_char_boundary(limit));
    text
}

fn print_stderr(level: ServiceLogLevel, target: &str, message: &str, detail: Option<&str>) {
    let _ = io::stderr()
        .lock()
        .write_all(app_log::format_line(level, target, message, detail).as_bytes());
}

pub(crate) fn record(
    level: ServiceLogLevel,
    target: &'static str,
    message: &'static str,
    detail: Option<String>,
) {
    match CURRENT.try_with(Arc::clone) {
        Ok(log) => log.record(level, target, message, detail),
        Err(_) => print_stderr(level, target, message, detail.as_deref()),
    }
}

pub(crate) fn task_detail(task: &pivor_core::TaskRecord) -> String {
    format!(
        "task_id={} | cli_id={:?} | state={:?}",
        task.id, task.cli_id, task.state
    )
}

pub(crate) fn io_detail(error: &io::Error) -> String {
    match error.raw_os_error() {
        Some(code) => format!("System error code {code} ({:?})", error.kind()),
        None => format!("{:?}", error.kind()),
    }
}

pub(crate) fn error_detail<E: 'static>(error: &E) -> String {
    let error = error as &dyn std::any::Any;
    if let Some(error) = error.downcast_ref::<io::Error>() {
        io_detail(error)
    } else if let Some(error) = error.downcast_ref::<rusqlite::Error>()
        && let Some(error) = error.sqlite_error()
    {
        format!(
            "SQLite error code {} ({:?})",
            error.extended_code, error.code
        )
    } else if let Some(error) = error.downcast_ref::<serde_json::Error>() {
        format!(
            "JSON {:?} at line {}, column {}",
            error.classify(),
            error.line(),
            error.column()
        )
    } else if let Some(error) = error.downcast_ref::<tokio::task::JoinError>() {
        if error.is_cancelled() {
            "Service operation cancelled".into()
        } else {
            "Service operation exited unexpectedly".into()
        }
    } else {
        std::any::type_name::<E>().into()
    }
}

pub(crate) fn spawn_blocking<F, T>(operation: F) -> JoinHandle<T>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    let log = CURRENT.try_with(Arc::clone).ok();
    tokio::task::spawn_blocking(move || match log {
        Some(log) => CURRENT.sync_scope(log, operation),
        None => operation(),
    })
}

pub(super) async fn subscribe(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    crate::task_stream::broadcast_events(state.log.updates.subscribe(), state.stop)
}

#[cfg(test)]
mod tests;
