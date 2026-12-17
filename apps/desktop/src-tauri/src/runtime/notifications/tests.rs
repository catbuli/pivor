use super::*;
use pivor_core::CliId;

fn task(id: &str, state: TaskState, updated_at: &str) -> TaskActivitySummary {
    TaskActivitySummary {
        id: id.into(),
        kind: TaskKind::Standard,
        session_id: id.into(),
        cli_id: CliId::Codex,
        agent_id: None,
        agent_name: None,
        caller: None,
        is_resume: false,
        state,
        queue_wait_reason: None,
        failure_category: None,
        stop_unconfirmed: false,
        updated_at: updated_at.into(),
        prompt_preview: "fixture".into(),
    }
}

#[test]
fn summary_tasks_neither_notify_nor_advance_the_business_watermark() {
    let mut tracker = TaskTracker::default();
    tracker.observe(&[task("previous", TaskState::Succeeded, "1")]);
    let mut summary = task("summary", TaskState::Running, "4");
    summary.kind = TaskKind::ContextSummary;
    assert!(tracker.observe(&[summary.clone()]).is_empty());
    assert!(!tracker.previous.contains_key(&summary.id));
    summary.state = TaskState::Failed;
    let tasks = [summary, task("business", TaskState::Failed, "3")];
    let notifications = tracker.observe(&tasks);
    assert_eq!(notifications.len(), 1);
    assert_eq!(notifications[0].0.id, "business");
    assert_eq!(notifications[0].1, TaskNotification::Failed);
}

#[test]
fn shared_task_states_preserve_notification_transitions() {
    #[derive(serde::Deserialize)]
    struct Case {
        state: TaskState,
        terminal: bool,
    }
    let cases: Vec<Case> = serde_json::from_str(include_str!(
        "../../../../../../crates/core/tests/fixtures/task-states.json"
    ))
    .unwrap();
    for case in cases {
        let mut tracker = TaskTracker::default();
        let observed = [task("current", TaskState::Running, "2")];
        let old = [task("history", case.state, "1")];
        if case.terminal {
            assert!(
                tracker
                    .observe(&[old[0].clone(), observed[0].clone()])
                    .is_empty()
            );
            assert!(tracker.observe(&observed).is_empty());
            assert!(tracker.observe(&old).is_empty());
        }
        assert!(TaskTracker::default().observe(&old).is_empty());
        let mut tracker = TaskTracker::default();
        tracker.observe(&observed);
        let updated = [task("current", case.state, "3")];
        let expected = match case.state {
            TaskState::Succeeded => Some(TaskNotification::Completed),
            TaskState::Failed => Some(TaskNotification::Failed),
            TaskState::Interrupted => Some(TaskNotification::Interrupted),
            TaskState::WaitingInput => Some(TaskNotification::Approval),
            _ => None,
        };
        assert_eq!(
            tracker
                .observe(&updated)
                .into_iter()
                .map(|(task, notification)| (task.id.as_str(), notification))
                .collect::<Vec<_>>(),
            expected
                .map(|notification| ("current", notification))
                .into_iter()
                .collect::<Vec<_>>(),
            "{:?}",
            case.state
        );
        let same_state = [task("current", case.state, "4")];
        assert!(tracker.observe(&same_state).is_empty());
    }
}

#[test]
fn notifications_report_start_and_completion_once() {
    let mut tracker = TaskTracker::default();
    assert!(tracker.observe(&[]).is_empty());
    let queued = [task("new", TaskState::Queued, "1")];
    let notifications = tracker.observe(&queued);
    assert_eq!(notifications.len(), 1);
    assert_eq!(notifications[0].0.id, "new");
    assert_eq!(notifications[0].1, TaskNotification::Started);
    assert!(tracker.observe(&queued).is_empty());
    assert!(
        tracker
            .observe(&[task("new", TaskState::Running, "2")])
            .is_empty()
    );
    let completed = [task("new", TaskState::Succeeded, "3")];
    let notifications = tracker.observe(&completed);
    assert_eq!(notifications.len(), 1);
    assert_eq!(notifications[0].1, TaskNotification::Completed);
    assert!(tracker.observe(&completed).is_empty());
}

#[test]
fn approval_notifications_are_sent_once_per_waiting_period() {
    let mut tracker = TaskTracker::default();
    tracker.observe(&[task("id", TaskState::Running, "1")]);
    for timestamp in ["2", "4"] {
        let waiting = [task("id", TaskState::WaitingInput, timestamp)];
        let notifications = tracker.observe(&waiting);
        assert_eq!(notifications.len(), 1);
        assert_eq!(notifications[0].1, TaskNotification::Approval);
        assert!(tracker.observe(&waiting).is_empty());
        assert!(
            tracker
                .observe(&[task("id", TaskState::Running, timestamp)])
                .is_empty()
        );
    }
}

#[test]
fn notifications_report_resumption_once() {
    let mut tracker = TaskTracker::default();
    tracker.observe(&[]);
    let mut resumed = task("resumed", TaskState::Queued, "1");
    resumed.is_resume = true;
    let tasks = [resumed];
    let notifications = tracker.observe(&tasks);
    assert_eq!(notifications.len(), 1);
    assert_eq!(notifications[0].1, TaskNotification::Resumed);
    assert!(tracker.observe(&tasks).is_empty());
}

#[test]
fn notifications_report_fast_tasks_only_at_completion() {
    let mut tracker = TaskTracker::default();
    tracker.observe(&[]);
    let completed = [
        task("fast", TaskState::Succeeded, "1"),
        task("interrupted", TaskState::Interrupted, "1"),
    ];
    let notifications = tracker.observe(&completed);
    assert_eq!(notifications.len(), 2);
    assert_eq!(notifications[0].0.id, "fast");
    assert_eq!(notifications[0].1, TaskNotification::Completed);
    assert_eq!(notifications[1].0.id, "interrupted");
    assert_eq!(notifications[1].1, TaskNotification::Interrupted);
    assert!(tracker.observe(&completed).is_empty());
    tracker.observe(&[]);
    assert!(tracker.observe(&completed).is_empty());
}

#[test]
fn notifications_skip_cancellation() {
    let mut tracker = TaskTracker::default();
    tracker.observe(&[task("running", TaskState::Running, "1")]);
    let cancelled = [
        task("running", TaskState::Cancelled, "2"),
        task("fast", TaskState::Cancelled, "3"),
    ];
    assert!(tracker.observe(&cancelled).is_empty());
    assert!(tracker.observe(&cancelled).is_empty());
}

#[test]
fn notification_titles_use_the_selected_locale_and_optional_caller() {
    let mut task = task("new", TaskState::Queued, "1");
    task.cli_id = CliId::Deepseek;
    let cases = [
        (
            TaskNotification::Approval,
            "notification.approval",
            "notification.approval",
        ),
        (
            TaskNotification::Started,
            "notification.started",
            "notification.startedWithCaller",
        ),
        (
            TaskNotification::Resumed,
            "notification.resumed",
            "notification.resumedWithCaller",
        ),
        (
            TaskNotification::Completed,
            "notification.completed",
            "notification.completedWithCaller",
        ),
        (
            TaskNotification::Failed,
            "notification.failed",
            "notification.failedWithCaller",
        ),
        (
            TaskNotification::Interrupted,
            "notification.interrupted",
            "notification.interruptedWithCaller",
        ),
    ];
    for (notification, without_caller, with_caller) in cases {
        for (caller, key) in [(" \t ", without_caller), (" Codex ", with_caller)] {
            task.caller = Some(caller.into());
            for locale in [Locale::En, Locale::ZhCn] {
                let expected = locale
                    .text(key)
                    .replace("{{cli}}", "DeepSeek Harness")
                    .replace("{{caller}}", "Codex");
                assert_eq!(notification.title(locale, &task), expected);
            }
            assert_ne!(
                notification.title(Locale::En, &task),
                notification.title(Locale::ZhCn, &task)
            );
        }
    }
}

#[test]
fn notifications_include_the_agent_and_cli_from_the_task_snapshot() {
    let mut task = task("new", TaskState::WaitingInput, "1");
    task.agent_name = Some("Code reviewer".into());
    task.prompt_preview = "Review the patch".into();
    for locale in [Locale::En, Locale::ZhCn] {
        assert_eq!(
            TaskNotification::Approval.title(locale, &task),
            locale.format("notification.approval", &[("cli", "Code reviewer · Codex")])
        );
        assert_eq!(
            notification_body(locale, &task),
            "Code reviewer · Codex\nReview the patch"
        );
    }
}

#[test]
fn blank_notification_previews_use_the_selected_locale() {
    let mut task = task("new", TaskState::Queued, "1");
    task.prompt_preview = " \n\t ".into();
    assert_eq!(
        notification_body(Locale::En, &task),
        "Codex\nClick to view task details"
    );
    assert_eq!(
        notification_body(Locale::ZhCn, &task),
        format!("Codex\n{}", Locale::ZhCn.text("notification.emptyPrompt"))
    );
}

#[test]
fn notification_body_normalizes_whitespace_and_limits_unicode_characters() {
    let mut task = task("new", TaskState::Queued, "1");
    task.prompt_preview = "  Fix\n\ttask\u{2003} details  ".into();
    assert_eq!(
        notification_body(Locale::En, &task),
        "Codex\nFix task details"
    );
    task.prompt_preview = "é".repeat(60);
    assert_eq!(
        notification_body(Locale::En, &task),
        format!("Codex\n{}", task.prompt_preview)
    );
    let prefix = format!("Fix {}", "é".repeat(55));
    task.prompt_preview = format!(" \nFix\t\n{}  task ", "é".repeat(55));
    assert_eq!(
        notification_body(Locale::ZhCn, &task),
        format!("Codex\n{prefix}…")
    );
}
