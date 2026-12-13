use super::{DesktopNavigation, DesktopState, TrayStatus, service::is_stopped, set_tray_status};
use crate::i18n::Locale;
use pivor_client::{ServiceClient, app_log, default_data_dir};
use pivor_core::{ApiError, ServiceLogLevel, TaskActivitySummary, TaskState};
use std::{collections::HashMap, time::Duration};
use tauri::Manager;
#[cfg(not(target_os = "macos"))]
use {
    std::sync::atomic::{AtomicI32, Ordering},
    tauri_plugin_notification::NotificationExt,
};

#[cfg(not(target_os = "macos"))]
static NOTIFICATION_ID: AtomicI32 = AtomicI32::new(1);

#[derive(Default)]
struct TaskTracker {
    previous: HashMap<String, TaskState>,
    watermark: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TaskNotification {
    Approval,
    Started,
    Resumed,
    Completed,
    Failed,
    Interrupted,
}

impl TaskNotification {
    fn title(self, locale: Locale, task: &TaskActivitySummary) -> String {
        let agent = task.cli_id.display_name();
        let caller = task
            .caller
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let key = match (self, caller.is_some()) {
            (Self::Approval, _) => "notification.approval",
            (Self::Started, false) => "notification.started",
            (Self::Started, true) => "notification.startedWithCaller",
            (Self::Resumed, false) => "notification.resumed",
            (Self::Resumed, true) => "notification.resumedWithCaller",
            (Self::Completed, false) => "notification.completed",
            (Self::Completed, true) => "notification.completedWithCaller",
            (Self::Failed, false) => "notification.failed",
            (Self::Failed, true) => "notification.failedWithCaller",
            (Self::Interrupted, false) => "notification.interrupted",
            (Self::Interrupted, true) => "notification.interruptedWithCaller",
        };
        locale.format(key, &[("agent", agent), ("caller", caller.unwrap_or(""))])
    }
}

fn notification_body(locale: Locale, prompt_preview: &str) -> String {
    const MAX_CHARS: usize = 60;
    let normalized = prompt_preview
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if normalized.is_empty() {
        return locale.text("notification.emptyPrompt").into();
    }
    let mut chars = normalized.chars();
    let mut body: String = chars.by_ref().take(MAX_CHARS).collect();
    if chars.next().is_some() {
        body.pop();
        body.push('…');
    }
    body
}

impl TaskTracker {
    fn observe<'a>(
        &mut self,
        tasks: &'a [TaskActivitySummary],
    ) -> Vec<(&'a TaskActivitySummary, TaskNotification)> {
        let notifications = tasks
            .iter()
            .filter_map(|task| {
                let watermark = self.watermark.as_ref()?;
                let previous = self.previous.get(&task.id);
                if previous.is_some_and(|state| state.is_terminal())
                    || (previous.is_none()
                        && task.state.is_terminal()
                        && task.updated_at <= *watermark)
                {
                    return None;
                }
                let notification = match task.state {
                    TaskState::WaitingInput if previous != Some(&TaskState::WaitingInput) => {
                        TaskNotification::Approval
                    }
                    TaskState::Succeeded => TaskNotification::Completed,
                    TaskState::Failed => TaskNotification::Failed,
                    TaskState::Interrupted => TaskNotification::Interrupted,
                    state if previous.is_none() && !state.is_terminal() => {
                        if task.is_resume {
                            TaskNotification::Resumed
                        } else {
                            TaskNotification::Started
                        }
                    }
                    _ => return None,
                };
                Some((task, notification))
            })
            .collect();
        self.watermark = Some(
            tasks
                .iter()
                .map(|task| task.updated_at.as_str())
                .chain(self.watermark.as_deref())
                .max()
                .unwrap_or_default()
                .to_owned(),
        );
        self.previous = tasks
            .iter()
            .map(|task| (task.id.clone(), task.state))
            .collect();
        notifications
    }
}

pub(super) async fn monitor(app: tauri::AppHandle) {
    let data_dir = default_data_dir();
    let mut tracker = TaskTracker::default();
    let mut connected = None;
    loop {
        let status = async {
            let client = ServiceClient::for_desktop(&data_dir).await?;
            let mut status = client.service_status().await?;
            for (id, state) in &tracker.previous {
                if !state.is_terminal()
                    && !status.recent_tasks.iter().any(|task| task.id == *id)
                    && let Ok(task) = client.task(id).await
                {
                    status.recent_tasks.push(task.into());
                }
            }
            let enabled = client.settings().await?.notifications_enabled;
            Ok::<_, ApiError>((status, enabled))
        }
        .await;
        let online = status.is_ok();
        if connected != Some(online) {
            let (level, message) = match (connected, online) {
                (Some(false), true) => (ServiceLogLevel::Info, "Service connection restored"),
                (_, true) => (ServiceLogLevel::Info, "Connected to the service"),
                (Some(true), false) => (ServiceLogLevel::Warn, "Service connection lost"),
                (_, false) => (ServiceLogLevel::Warn, "Disconnected from the service"),
            };
            connected = Some(online);
            let _ = app_log::append(&data_dir, level, "desktop/runtime", message, None);
        }
        match status {
            Ok((status, enabled)) => {
                let count = status
                    .recent_tasks
                    .iter()
                    .filter(|task| !task.state.is_terminal())
                    .count();
                set_tray_status(&app, TrayStatus::Active(count));
                for (task, notification) in tracker.observe(&status.recent_tasks) {
                    if enabled {
                        let locale = app.state::<DesktopState>().locale();
                        let navigation = DesktopNavigation {
                            page: "activity".into(),
                            task_id: Some(task.id.clone()),
                            session_id: Some(task.session_id.clone()),
                        };
                        let title = notification.title(locale, task);
                        let body = notification_body(locale, &task.prompt_preview);
                        #[cfg(target_os = "macos")]
                        {
                            let app = app.clone();
                            tauri::async_runtime::spawn(async move {
                                let _ = send_notification(&app, &title, &body, navigation).await;
                            });
                        }
                        #[cfg(not(target_os = "macos"))]
                        let _ = send_notification(&app, &title, &body, navigation).await;
                    }
                }
            }
            Err(_) => {
                set_tray_status(
                    &app,
                    if is_stopped() {
                        TrayStatus::Stopped
                    } else {
                        TrayStatus::Disconnected
                    },
                );
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

async fn send_notification(
    app: &tauri::AppHandle,
    title: &str,
    body: &str,
    navigation: DesktopNavigation,
) -> Result<(), ApiError> {
    #[cfg(target_os = "macos")]
    let result = crate::macos_notifications::send(app, title, body, navigation).await;
    #[cfg(not(target_os = "macos"))]
    let result = app
        .notification()
        .builder()
        .id(NOTIFICATION_ID.fetch_add(1, Ordering::Relaxed))
        .title(title)
        .body(body)
        .auto_cancel()
        .extra("navigation", navigation)
        .show()
        .map_err(|error| error.to_string());
    if result.is_err() {
        let _ = app_log::append(
            &default_data_dir(),
            ServiceLogLevel::Warn,
            "desktop/notify",
            "Could not send the system notification",
            Some("notification_failed"),
        );
    }
    result.map_err(|error| ApiError::new("notification_failed", error))
}

#[tauri::command]
pub async fn test_notification(app: tauri::AppHandle) -> Result<(), ApiError> {
    let locale = app.state::<DesktopState>().locale();
    send_notification(
        &app,
        locale.text("notification.testTitle"),
        locale.text("notification.testBody"),
        DesktopNavigation {
            page: "service".into(),
            task_id: None,
            session_id: None,
        },
    )
    .await
}

#[cfg(test)]
mod tests;
