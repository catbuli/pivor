use super::{
    DesktopNavigation, DesktopState, navigate, prompt_preview, service, set_tray_status, tray_image,
};
use crate::i18n::Locale;
use pivor_core::{QueueWaitReason, ServiceStart, TaskActivitySummary, TaskState};
use tauri::{
    AppHandle, Manager, Wry,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct TrayTaskItem {
    id: String,
    session_id: String,
    executor: String,
    state: TaskState,
    queue_wait_reason: Option<QueueWaitReason>,
    prompt_preview: String,
    updated_at: String,
}

impl From<&TaskActivitySummary> for TrayTaskItem {
    fn from(task: &TaskActivitySummary) -> Self {
        Self {
            id: task.id.clone(),
            session_id: task.session_id.clone(),
            executor: task
                .cli_id
                .display_name_with_agent(task.agent_name.as_deref()),
            state: task.state,
            queue_wait_reason: task.queue_wait_reason,
            prompt_preview: task.prompt_preview.clone(),
            updated_at: task.updated_at.clone(),
        }
    }
}

impl TrayTaskItem {
    fn priority(&self) -> u8 {
        match self.state {
            TaskState::WaitingInput => 0,
            TaskState::Queued => 2,
            _ => 1,
        }
    }
    fn label(&self, locale: Locale) -> String {
        let key = match self.state {
            TaskState::WaitingInput => "tray.taskApproval",
            TaskState::Queued
                if self.queue_wait_reason == Some(QueueWaitReason::ContextSummary) =>
            {
                "tray.taskSummarizing"
            }
            TaskState::Queued => "tray.taskQueued",
            _ => "tray.taskRunning",
        };
        locale.format(
            key,
            &[
                ("cli", &self.executor),
                ("prompt", &prompt_preview(locale, &self.prompt_preview, 28)),
            ],
        )
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) enum TrayStatus {
    #[default]
    Connecting,
    Online(Vec<TrayTaskItem>),
    Stopped,
    Disconnected,
}

impl TrayStatus {
    pub(super) fn online(mut tasks: Vec<TrayTaskItem>) -> Self {
        tasks.sort_by(|a, b| {
            a.priority()
                .cmp(&b.priority())
                .then_with(|| b.updated_at.cmp(&a.updated_at))
                .then_with(|| a.id.cmp(&b.id))
        });
        Self::Online(tasks)
    }

    fn title(&self) -> Option<String> {
        match self {
            Self::Online(tasks) if !tasks.is_empty() => Some(tasks.len().to_string()),
            _ => None,
        }
    }

    fn label(&self, locale: Locale) -> String {
        let key = match self {
            Self::Connecting => "tray.connecting",
            Self::Stopped => "tray.stopped",
            Self::Disconnected => "tray.disconnected",
            Self::Online(tasks) if tasks.is_empty() => "tray.serviceRunning",
            Self::Online(tasks) => {
                let approvals = tasks
                    .iter()
                    .filter(|t| t.state == TaskState::WaitingInput)
                    .count();
                let key = if approvals > 0 {
                    "tray.serviceRunningWithApprovals"
                } else {
                    "tray.serviceRunningWithTasks"
                };
                return locale.format(
                    key,
                    &[
                        ("count", &tasks.len().to_string()),
                        ("approvalCount", &approvals.to_string()),
                    ],
                );
            }
        };
        locale.text(key).into()
    }
}

fn visible_tasks(tasks: &[TrayTaskItem]) -> (&[TrayTaskItem], usize) {
    let count = tasks.len().min(5);
    (&tasks[..count], tasks.len() - count)
}

#[derive(Default)]
pub(super) struct TrayState {
    pub(super) locale: Locale,
    pub(super) status: TrayStatus,
}

impl TrayState {
    fn menu(&self, app: &AppHandle, header: &str) -> tauri::Result<Menu<Wry>> {
        let menu = Menu::new(app)?;
        let locale = self.locale;
        let add = |id: &str, label: &str, enabled: bool| {
            menu.append(&MenuItem::with_id(app, id, label, enabled, None::<&str>)?)
        };
        add("status", header, false)?;
        match &self.status {
            TrayStatus::Stopped | TrayStatus::Disconnected => {
                add("start_service", locale.text("tray.startService"), true)?
            }
            TrayStatus::Connecting => {}
            TrayStatus::Online(tasks) if tasks.is_empty() => {
                add("idle", locale.text("tray.noActiveTasks"), false)?
            }
            TrayStatus::Online(tasks) => {
                let (visible, remaining) = visible_tasks(tasks);
                for task in visible {
                    add(
                        &format!("task:{}", task.id),
                        &task.label(locale).replace('&', "&&"),
                        true,
                    )?;
                }
                if remaining > 0 {
                    add(
                        "activity",
                        &locale
                            .format("tray.moreActiveTasks", &[("count", &remaining.to_string())]),
                        true,
                    )?;
                }
            }
        }
        menu.append(&PredefinedMenuItem::separator(app)?)?;
        add("show", locale.text("tray.show"), true)?;
        add("activity", locale.text("tray.activity"), true)?;
        add("service", locale.text("tray.backgroundService"), true)?;
        menu.append(&PredefinedMenuItem::separator(app)?)?;
        menu.append(&MenuItem::with_id(
            app,
            "quit",
            locale.text("tray.quit"),
            true,
            Some("CmdOrCtrl+Q"),
        )?)?;
        Ok(menu)
    }

    pub(super) fn refresh(&self, app: &AppHandle) {
        if let Some(tray) = app.tray_by_id("pivor") {
            let header = self.status.label(self.locale);
            if let Ok(menu) = self.menu(app, &header) {
                let _ = tray.set_menu(Some(menu));
            }
            let _ = tray.set_title(self.status.title());
            let _ = tray.set_tooltip(Some(
                self.locale.format("tray.tooltip", &[("status", &header)]),
            ));
        }
    }
}

fn open_page(app: &AppHandle, page: &str) {
    navigate(
        app,
        DesktopNavigation {
            page: page.into(),
            task_id: None,
            session_id: None,
        },
    );
}

fn handle_event(app: &AppHandle, id: &str) {
    match id {
        "show" => open_page(app, "dashboard"),
        "activity" | "service" => open_page(app, id),
        "quit" => app.exit(0),
        "start_service" => {
            set_tray_status(app, TrayStatus::Connecting);
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                if matches!(
                    service::control_service("start".into(), None).await,
                    Err(_) | Ok(Some(ServiceStart::VersionMismatch(_)))
                ) {
                    open_page(&app, "service");
                }
            });
        }
        _ => {
            let Some(id) = id.strip_prefix("task:") else {
                return;
            };
            let state = app.state::<DesktopState>();
            let tray = state.tray.lock().expect("Desktop tray state poisoned");
            let TrayStatus::Online(tasks) = &tray.status else {
                return;
            };
            let Some(task) = tasks.iter().find(|t| t.id == id) else {
                return;
            };
            let navigation = DesktopNavigation {
                page: "activity".into(),
                task_id: Some(task.id.clone()),
                session_id: Some(task.session_id.clone()),
            };
            drop(tray);
            navigate(app, navigation);
        }
    }
}

pub(super) fn setup(app: &AppHandle) -> tauri::Result<()> {
    let state = app.state::<DesktopState>();
    let tray = state.tray.lock().expect("Desktop tray state poisoned");
    let header = tray.status.label(tray.locale);
    TrayIconBuilder::with_id("pivor")
        .icon_templated(tray_image())
        .tooltip(tray.locale.format("tray.tooltip", &[("status", &header)]))
        .menu(&tray.menu(app, &header)?)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| handle_event(app, event.id.as_ref()))
        .build(app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use TaskState::{Queued, Running, WaitingInput};
    use pivor_core::CliId;

    fn task(id: &str, state: TaskState, time: &str) -> TrayTaskItem {
        TrayTaskItem {
            id: id.into(),
            session_id: "session".into(),
            executor: CliId::Codex.display_name().into(),
            state,
            queue_wait_reason: None,
            prompt_preview: "review".into(),
            updated_at: time.into(),
        }
    }

    #[test]
    fn orders_by_priority_recency_and_id_before_limiting() {
        let status = TrayStatus::online(vec![
            task("q", Queued, "9"),
            task("c", Running, "2"),
            task("b", Running, "2"),
            task("a", Running, "1"),
            task("d", Running, "3"),
            task("e", WaitingInput, "0"),
            task("f", WaitingInput, "1"),
        ]);
        assert_eq!(status.title().as_deref(), Some("7"));
        assert_eq!(
            status.label(Locale::ZhCn),
            "Pivor 服务运行中 · 2 项待审批，7 个活动任务"
        );
        let TrayStatus::Online(tasks) = status else {
            panic!()
        };
        let (visible, more) = visible_tasks(&tasks);
        assert_eq!(
            visible.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            ["f", "e", "d", "b", "c"]
        );
        assert_eq!(more, 2);
        assert_eq!(visible_tasks(visible).1, 0);
        assert_eq!(tasks.last().unwrap().state, Queued);
    }

    #[test]
    fn shared_task_states_keep_active_tray_items_in_priority_order() {
        #[derive(serde::Deserialize)]
        struct Case {
            state: TaskState,
            active: bool,
        }
        let cases: Vec<Case> = serde_json::from_str(include_str!(
            "../../../../../crates/core/tests/fixtures/task-states.json"
        ))
        .unwrap();
        let mut expected = Vec::new();
        let mut active = Vec::new();
        for case in cases {
            let id = serde_json::to_value(case.state).unwrap();
            let id = id.as_str().unwrap();
            if case.active {
                expected.push(id.to_owned());
            }
            if !case.state.is_terminal() {
                active.push(task(id, case.state, "1"));
            }
        }
        let TrayStatus::Online(tasks) = TrayStatus::online(active) else {
            panic!()
        };
        let mut actual: Vec<_> = tasks.iter().map(|item| item.id.clone()).collect();
        actual.sort();
        expected.sort();
        assert_eq!(actual, expected);
        assert_eq!(
            tasks.iter().map(|item| item.state).collect::<Vec<_>>(),
            [
                WaitingInput,
                TaskState::Cancelling,
                Running,
                TaskState::Starting,
                Queued
            ]
        );
    }

    #[test]
    fn formats_task_previews() {
        let mut item = task("a", WaitingInput, "1");
        item.prompt_preview = "  one\n\t two  ".into();
        assert_eq!(item.label(Locale::En), "[Approval] Codex · one two");
        item.prompt_preview = " \t ".into();
        assert!(
            item.label(Locale::ZhCn)
                .ends_with(Locale::ZhCn.text("notification.emptyPrompt"))
        );
        item.prompt_preview = "测".repeat(28);
        assert!(item.label(Locale::En).ends_with(&item.prompt_preview));
        item.prompt_preview.push('试');
        assert!(
            item.label(Locale::En)
                .ends_with(&format!("{}…", "测".repeat(27)))
        );
    }

    #[test]
    fn queued_target_reports_context_summary_wait() {
        let mut item = task("target", Queued, "1");
        item.queue_wait_reason = Some(QueueWaitReason::ContextSummary);
        assert_eq!(
            item.label(Locale::En),
            "[Summarizing context] Codex · review"
        );
    }

    #[test]
    fn formats_the_agent_and_cli_from_the_task_snapshot() {
        let task: TaskActivitySummary = serde_json::from_value(serde_json::json!({
            "id": "a",
            "session_id": "session",
            "cli_id": "codex",
            "agent_name": "Code reviewer",
            "state": "waiting_input",
            "prompt_preview": "Review the patch",
            "updated_at": "1"
        }))
        .unwrap();
        let item = TrayTaskItem::from(&task);
        assert_eq!(
            item.label(Locale::En),
            "[Approval] Code reviewer · Codex · Review the patch"
        );
    }

    #[test]
    fn headers_and_badges_follow_service_state() {
        for (status, label) in [
            (TrayStatus::Connecting, "Connecting to Pivor Service…"),
            (TrayStatus::Stopped, "Pivor Service stopped"),
            (TrayStatus::Disconnected, "Pivor Service disconnected"),
            (TrayStatus::online(vec![]), "Pivor Service running"),
        ] {
            assert_eq!(status.title(), None);
            assert_eq!(status.label(Locale::En), label);
        }
        let status = TrayStatus::online(vec![task("a", Running, "1")]);
        assert_eq!(status.title().as_deref(), Some("1"));
        assert_eq!(status.label(Locale::En), "Pivor Service running · 1 active");
    }

    #[test]
    fn snapshots_ignore_input_order_but_detect_task_changes() {
        let snapshot = TrayStatus::online(vec![task("a", Running, "1"), task("b", Queued, "2")]);
        assert_eq!(
            snapshot,
            TrayStatus::online(vec![task("b", Queued, "2"), task("a", Running, "1")])
        );
        assert_ne!(
            snapshot,
            TrayStatus::online(vec![task("a", WaitingInput, "1"), task("b", Queued, "2")])
        );
        assert_ne!(
            snapshot,
            TrayStatus::online(vec![task("a", Running, "3"), task("b", Queued, "2")])
        );
    }
}
