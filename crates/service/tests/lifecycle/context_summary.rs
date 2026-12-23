use super::{
    handoff::{handoff, review, start},
    *,
};

pub(super) async fn configure(harness: &Harness, cli: CliId, concurrency: u32) {
    let mut settings = harness.client.settings().await.unwrap();
    settings.max_concurrent_tasks = concurrency;
    settings.context_summary = ContextSummaryConfig {
        enabled: true,
        cli_id: Some(cli),
        ..Default::default()
    };
    harness.client.save_settings(&settings).await.unwrap();
}

pub(super) fn request(source: &TaskRecord, target: CliId) -> HandoffTaskRequest {
    let mut request = review(source);
    request.cli_id = Some(target);
    request.history_scope = Some(HandoffHistoryScope::Chain);
    request.include_prompt = Some(true);
    request.include_output = Some(true);
    request.include_steps = Some(true);
    request
}

pub(super) fn summary_id(target: &TaskRecord) -> &str {
    target
        .handoff
        .as_ref()
        .unwrap()
        .summary_task_id
        .as_deref()
        .unwrap()
}

pub(super) fn delivered(harness: &Harness) -> String {
    fixture_arguments(&harness.workspace)
        .last()
        .unwrap()
        .clone()
}

fn reference(harness: &Harness) -> Value {
    let input = delivered(harness);
    let (_, json) = input.split_once("<pivor-handoff-reference>\n").unwrap();
    let (json, _) = json.split_once("\n</pivor-handoff-reference>").unwrap();
    serde_json::from_str(json).unwrap()
}

async fn resume(harness: &Harness, previous: &TaskRecord, prompt: &str) -> TaskRecord {
    let next = harness
        .client
        .resume(&harness.continuation(&previous.id, prompt))
        .await
        .unwrap();
    let next = harness.finished(&next.id).await;
    assert_eq!(next.state, TaskState::Succeeded, "{:?}", next.error);
    next
}

pub(super) fn resolution(
    task: &TaskRecord,
    status: ContextSummaryStatus,
    reason: Option<ContextSummaryReason>,
) {
    let handoff = task.handoff.as_ref().unwrap();
    assert_eq!(handoff.summary_status, Some(status));
    assert_eq!(handoff.summary_reason, reason);
    assert!(task.error.is_none());
    assert!(task.failure.is_none());
}

#[tokio::test]
async fn disabled_and_legacy_settings_stay_compatible_and_slot_is_not_an_agent() {
    let h = Harness::new().await;
    let mut settings = h.client.settings().await.unwrap();
    assert!(!settings.context_summary.enabled);
    assert!(settings.context_summary.cli_id.is_none());
    let mut old = serde_json::to_value(&settings).unwrap();
    old.as_object_mut().unwrap().remove("context_summary");
    assert_eq!(
        serde_json::from_value::<Settings>(old)
            .unwrap()
            .context_summary,
        ContextSummaryConfig::default()
    );

    let source = start(&h, "summary-source:success").await;
    let target = handoff(&h, &request(&source, CliId::Codex)).await;
    resolution(
        &target,
        ContextSummaryStatus::Skipped,
        Some(ContextSummaryReason::Disabled),
    );
    assert!(reference(&h).get("context_summary").is_none());

    settings.context_summary.enabled = true;
    assert_eq!(
        h.client.save_settings(&settings).await.unwrap_err().code,
        "invalid_settings"
    );
    settings.context_summary.cli_id = Some(CliId::Hermes);
    assert_eq!(
        h.client.save_settings(&settings).await.unwrap_err().code,
        "unsupported_capability"
    );
    settings.context_summary.enabled = false;
    settings.context_summary.reasoning_effort = Some("keep-while-disabled".into());
    settings = h.client.save_settings(&settings).await.unwrap();
    assert_eq!(
        settings.context_summary.reasoning_effort.as_deref(),
        Some("keep-while-disabled")
    );
    settings.context_summary.enabled = true;
    settings.context_summary.cli_id = Some(CliId::Deepseek);
    settings.context_summary.model = Some("unsupported".into());
    assert_eq!(
        h.client.save_settings(&settings).await.unwrap_err().code,
        "invalid_request"
    );
    settings.context_summary.cli_id = Some(CliId::Codex);
    settings.context_summary.model = Some("fixture-fast".into());
    assert_eq!(
        h.client.save_settings(&settings).await.unwrap_err().code,
        "unsupported_reasoning_effort"
    );
    settings.context_summary.reasoning_effort = Some("high".into());
    let saved = h.client.save_settings(&settings).await.unwrap();
    assert!(saved.agents.is_empty());
    assert!(h.client.agents().await.unwrap().is_empty());
    h.close().await;
}

#[tokio::test]
async fn deepseek_context_summary_uses_read_only_headless_with_slot_overrides() {
    let h = Harness::new().await;
    let mut settings = h.client.settings().await.unwrap();
    let cli = settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Deepseek)
        .unwrap();
    cli.permission = PermissionMode::AllowEdits;
    cli.auto_review = true;
    cli.deepseek_sandbox.writable_roots =
        vec![h.dir.path().join("draft").to_string_lossy().into_owned()];
    settings.context_summary = ContextSummaryConfig {
        enabled: true,
        cli_id: Some(CliId::Deepseek),
        model: Some("custom/deepseek-flash".into()),
        reasoning_effort: Some("medium".into()),
    };
    h.client.save_settings(&settings).await.unwrap();
    let source = start(&h, "summary-source:success").await;
    let target = handoff(&h, &request(&source, CliId::Codex)).await;
    resolution(&target, ContextSummaryStatus::Summarized, None);
    let summary = h.client.task(summary_id(&target)).await.unwrap();
    assert_eq!(summary.kind, TaskKind::ContextSummary);
    assert_eq!(summary.cli_id, CliId::Deepseek);
    assert_eq!(summary.state, TaskState::Succeeded, "{summary:?}");
    assert_eq!(summary.permission, Some(PermissionMode::ReadOnly));
    let context = summary.permission_context.as_ref().unwrap();
    assert!(!context.auto_review);
    assert_eq!(
        context
            .deepseek_sandbox
            .as_ref()
            .unwrap()
            .writable_root_count,
        0
    );
    assert_eq!(
        summary.resolved_model.as_deref(),
        Some("custom/deepseek-flash")
    );
    assert_eq!(summary.resolved_reasoning_effort.as_deref(), Some("medium"));
    assert_eq!(summary.validation, Some(OutputValidation::Valid));
    assert!(summary.provider_session_id.is_none());
    assert!(!std::path::Path::new(&summary.cwd).exists());
    assert_eq!(reference(&h)["context_summary"]["objective"], "plain JSON");
    h.close().await;
}

#[tokio::test]
async fn chain_uses_one_native_summary_then_rate_limit_falls_back_and_resumes_do_not_reinject() {
    let h = Harness::new().await;
    initialize_git_repository(&h.workspace);
    configure(&h, CliId::Codex, 1).await;
    let mut settings = h.client.settings().await.unwrap();
    let extra_root = h.dir.path().join("summary-extra-root");
    std::fs::create_dir(&extra_root).unwrap();
    settings.clis[0].permission = PermissionMode::AllowEdits;
    settings.clis[0].auto_review = true;
    settings.clis[0].codex_sandbox = CodexSandboxConfig {
        network_access: true,
        writable_roots: vec![extra_root.to_string_lossy().into_owned()],
    };
    h.client.save_settings(&settings).await.unwrap();
    let a1 = start(&h, "initial requirement").await;
    let a2 = resume(&h, &a1, "summary-source:success").await;
    let a3 = resume(&h, &a2, "Latest authorized user instruction").await;
    std::fs::write(h.workspace.join("live-change.txt"), "private-live-content").unwrap();
    let mut b_request = request(&a3, CliId::Zcode);
    b_request.include_changes = Some(true);
    b_request.include_diff_stats = Some(true);
    b_request.idempotency_key = Some("summary-chain".into());
    let b1 = handoff(&h, &b_request).await;
    resolution(&b1, ContextSummaryStatus::Summarized, None);
    let s1 = h.client.task(summary_id(&b1)).await.unwrap();
    assert_eq!(s1.kind, TaskKind::ContextSummary);
    assert_eq!(s1.summary_origin.as_ref().unwrap().source_task_id, a3.id);
    assert_eq!(s1.summary_origin.unwrap().target_task_id, b1.id);
    assert_eq!(s1.permission, Some(PermissionMode::ReadOnly));
    let context = s1.permission_context.as_ref().unwrap();
    assert!(!context.auto_review);
    assert_eq!(
        context.codex_sandbox,
        Some(CodexSandboxSummary {
            network_access: false,
            writable_root_count: 0,
        })
    );
    assert_eq!(s1.validation, Some(OutputValidation::Valid));
    assert!(s1.files.is_none() && s1.parent_task_id.is_none() && s1.handoff.is_none());
    assert!(s1.worktree_path.is_none() && !s1.interactive_approval);
    assert!(!std::path::Path::new(&s1.cwd).exists());
    assert!(s1.events.is_empty());
    assert_eq!(h.client.handoff(&b_request).await.unwrap().id, b1.id);
    assert_eq!(b1.prompt, b_request.prompt);
    let data = reference(&h);
    assert_eq!(data["source_task_id"], a3.id);
    assert_eq!(data["turns"][0]["prompt"], a3.prompt);
    let second = data["turns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|turn| turn["task_id"] == a2.id)
        .unwrap();
    assert_eq!(second["answer_truncated"], true);
    assert_eq!(second["actions"][0]["exit_code"], 9);
    assert_eq!(data["context_summary"]["objective"], "native schema");
    assert!(
        data["live_workspace_changes"]["paths_relative_to_cwd"]
            .as_array()
            .unwrap()
            .iter()
            .any(|path| path == "live-change.txt")
    );
    assert!(!delivered(&h).contains("private-live-content"));

    let b2 = resume(&h, &b1, "summary-source:rate").await;
    assert_eq!(delivered(&h), b2.prompt);
    let c1 = handoff(&h, &request(&b2, CliId::Codex)).await;
    resolution(
        &c1,
        ContextSummaryStatus::Fallback,
        Some(ContextSummaryReason::ExecutionFailed),
    );
    let s2 = h.client.task(summary_id(&c1)).await.unwrap();
    assert_eq!(s2.failure.unwrap().category, TaskFailureCategory::RateLimit);
    let data = reference(&h);
    assert_eq!(data["turns"][0]["task_id"], b2.id);
    assert!(
        data["turns"]
            .as_array()
            .unwrap()
            .iter()
            .any(|turn| turn["task_id"] == a3.id)
    );
    assert!(data.get("context_summary").is_none());
    let c2 = resume(&h, &c1, "Finish review").await;
    assert_eq!(delivered(&h), c2.prompt);
    assert_eq!(summary_id(&c2), summary_id(&c1));
    assert_eq!(h.client.history_usage().await.unwrap().task_count, 9);
    h.close().await;
}

#[tokio::test]
async fn threshold_omission_and_pure_git_gate_summary() {
    let h = Harness::new().await;
    initialize_git_repository(&h.workspace);
    configure(&h, CliId::Zcode, 1).await;
    let first = start(&h, "summary-text:12288").await;
    let below = resume(&h, &first, "summary-text:12287").await;
    let mut below_request = request(&below, CliId::Codex);
    below_request.include_prompt = Some(false);
    let target = handoff(&h, &below_request).await;
    resolution(
        &target,
        ContextSummaryStatus::Skipped,
        Some(ContextSummaryReason::BelowThreshold),
    );
    let exact_first = start(&h, "summary-text:12288").await;
    let exact = resume(&h, &exact_first, "summary-text:12288").await;
    let mut exact_request = request(&exact, CliId::Codex);
    exact_request.include_prompt = Some(false);
    let target = handoff(&h, &exact_request).await;
    resolution(&target, ContextSummaryStatus::Summarized, None);
    assert_eq!(reference(&h)["context_summary"]["objective"], "plain JSON");

    let mut last = start(&h, "Short original requirement").await;
    for index in 1..7 {
        last = resume(&h, &last, &format!("Small turn {index}")).await;
    }
    let target = handoff(&h, &request(&last, CliId::Codex)).await;
    resolution(&target, ContextSummaryStatus::Summarized, None);
    assert_eq!(reference(&h)["turns_omitted"], 1);

    let mut git_only = review(&last);
    git_only.include_changes = Some(true);
    let target = handoff(&h, &git_only).await;
    resolution(
        &target,
        ContextSummaryStatus::Skipped,
        Some(ContextSummaryReason::BelowThreshold),
    );
    h.close().await;
}

#[tokio::test]
async fn invalid_oversized_and_unprofitable_summaries_keep_deterministic_history() {
    let h = Harness::new().await;
    for cli in [CliId::Codex, CliId::Deepseek] {
        configure(&h, cli, 1).await;
        for (mode, reason) in [
            ("invalid", ContextSummaryReason::InvalidOutput),
            ("empty", ContextSummaryReason::InvalidOutput),
            ("extra", ContextSummaryReason::InvalidOutput),
            ("many-items", ContextSummaryReason::InvalidOutput),
            ("multibyte", ContextSummaryReason::InvalidOutput),
            ("truncated", ContextSummaryReason::InvalidOutput),
            ("no-gain", ContextSummaryReason::InsufficientReduction),
            ("auth", ContextSummaryReason::ExecutionFailed),
            ("network", ContextSummaryReason::ExecutionFailed),
        ] {
            let source = start(&h, &format!("summary-source:{mode}")).await;
            let target = handoff(&h, &request(&source, CliId::Codex)).await;
            resolution(&target, ContextSummaryStatus::Fallback, Some(reason));
            assert!(delivered(&h).contains(&format!("summary-mode:{mode}")));
            let summary = h.client.task(summary_id(&target)).await.unwrap();
            assert!(!std::path::Path::new(&summary.cwd).exists());
        }
    }
    let source = start(&h, "summary-source:invalid").await;
    let mut legacy = review(&source);
    legacy.include_output = Some(true);
    let target = handoff(&h, &legacy).await;
    resolution(
        &target,
        ContextSummaryStatus::Fallback,
        Some(ContextSummaryReason::InvalidOutput),
    );
    let legacy: Value = serde_json::from_str(delivered(&h).lines().nth(1).unwrap()).unwrap();
    assert_eq!(
        legacy["source_output"],
        &source.output[..source.output.floor_char_boundary(8 * 1024)]
    );
    let mut settings = h.client.settings().await.unwrap();
    settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Deepseek)
        .unwrap()
        .executable = "/missing/summary-cli".into();
    h.client.save_settings(&settings).await.unwrap();
    let source = start(&h, "summary-source:success").await;
    let target = handoff(&h, &request(&source, CliId::Codex)).await;
    resolution(
        &target,
        ContextSummaryStatus::Skipped,
        Some(ContextSummaryReason::Unavailable),
    );
    h.close().await;
}

#[tokio::test]
async fn storage_failures_in_summary_registration_or_resolution_leave_the_target_runnable() {
    let h = Harness::new().await;
    configure(&h, CliId::Codex, 1).await;
    let source = start(&h, "summary-source:success").await;
    let db = rusqlite::Connection::open(h.dir.path().join("data/pivor.sqlite3")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER reject_summary_insert BEFORE INSERT ON tasks
        WHEN json_extract(NEW.data, '$.kind') = 'context_summary'
        BEGIN SELECT RAISE(ABORT, 'summary insert rejected'); END",
    )
    .unwrap();
    let req = request(&source, CliId::Codex);
    let without_registration = handoff(&h, &req).await;
    resolution(
        &without_registration,
        ContextSummaryStatus::Skipped,
        Some(ContextSummaryReason::Unavailable),
    );
    assert!(
        without_registration
            .handoff
            .unwrap()
            .summary_task_id
            .is_none()
    );
    assert!(reference(&h).get("context_summary").is_none());
    db.execute_batch(
        "DROP TRIGGER reject_summary_insert;
        CREATE TRIGGER reject_summary_resolution BEFORE UPDATE ON tasks
        WHEN json_extract(NEW.data, '$.handoff.summary_status') = 'summarized'
        BEGIN SELECT RAISE(ABORT, 'summary resolution rejected'); END",
    )
    .unwrap();
    let without_resolution = handoff(&h, &req).await;
    resolution(
        &without_resolution,
        ContextSummaryStatus::Fallback,
        Some(ContextSummaryReason::Unavailable),
    );
    assert!(reference(&h).get("context_summary").is_none());
    assert!(delivered(&h).contains("summary-mode:success"));
    h.close().await;
}
