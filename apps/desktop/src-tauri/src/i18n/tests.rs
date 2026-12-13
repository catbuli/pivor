use super::*;

#[test]
fn both_desktop_locales_load_with_all_native_messages() {
    let keys = [
        "tray.activity",
        "tray.backgroundService",
        "tray.moreActiveTasks",
        "tray.serviceRunning",
        "tray.serviceRunningWithApprovals",
        "tray.serviceRunningWithTasks",
        "tray.startService",
        "tray.taskApproval",
        "tray.taskQueued",
        "tray.taskRunning",
        "tray.connecting",
        "tray.disconnected",
        "tray.noActiveTasks",
        "tray.quit",
        "tray.show",
        "tray.stopped",
        "tray.tooltip",
        "notification.completed",
        "notification.completedWithCaller",
        "notification.emptyPrompt",
        "notification.failed",
        "notification.failedWithCaller",
        "notification.interrupted",
        "notification.interruptedWithCaller",
        "notification.resumed",
        "notification.resumedWithCaller",
        "notification.started",
        "notification.startedWithCaller",
        "notification.testBody",
        "notification.testTitle",
    ];
    for (id, locale) in [("en", Locale::En), ("zh-CN", Locale::ZhCn)] {
        assert_eq!(Locale::from_id(id), Some(locale));
        assert!(locale.messages().contains_key("language.name"));
        for key in keys {
            let value = locale
                .messages()
                .get(key)
                .unwrap_or_else(|| panic!("{id}: {key}"));
            assert!(!value.is_empty(), "{id}: {key}");
        }
    }
    assert_eq!(Locale::from_id("fr"), None);
}

#[test]
fn interpolation_replaces_named_parameters_without_expanding_values() {
    assert_eq!(
        interpolate(
            "{{caller}} started {{agent}} for {{caller}} ({{unknown}})",
            &[("agent", "Codex"), ("caller", "{{agent}}")],
        ),
        "{{agent}} started Codex for {{agent}} ({{unknown}})"
    );
    assert_eq!(
        Locale::En.format("tray.serviceRunningWithTasks", &[("count", "3")]),
        "MCP Server running · 3 active"
    );
    let label = Locale::ZhCn.format("tray.serviceRunningWithTasks", &[("count", "3")]);
    assert_eq!(
        label,
        Locale::ZhCn
            .text("tray.serviceRunningWithTasks")
            .replace("{{count}}", "3")
    );
    assert_ne!(label, "MCP Server running · 3 active");
    assert_eq!(
        Locale::ZhCn.format("tray.tooltip", &[("status", &label)]),
        format!("Pivor - {label}")
    );
}
