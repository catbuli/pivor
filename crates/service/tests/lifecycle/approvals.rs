use super::*;

async fn setup(cli: CliId) -> Harness {
    let h = Harness::new().await;
    let mut settings = h.client.settings().await.unwrap();
    let cli = settings.clis.iter_mut().find(|a| a.id == cli).unwrap();
    cli.interactive_approval = true;
    cli.permission = PermissionMode::AllowEdits;
    h.client.save_settings(&settings).await.unwrap();
    h
}

async fn pending(h: &Harness, cli_id: CliId, timeout: u32) -> TaskRecord {
    pending_request(
        h,
        &StartTaskRequest {
            cli_id: Some(cli_id),
            timeout_secs: Some(timeout),
            ..h.request("review")
        },
    )
    .await
}

async fn pending_request(h: &Harness, request: &StartTaskRequest) -> TaskRecord {
    let started = h.client.start(request).await.unwrap();
    assert!(started.wait_command.is_none() && started.interactive_approval);
    let record = h
        .client
        .wait(&WaitTaskRequest {
            task_id: started.id,
            timeout_secs: Some(5),
        })
        .await
        .unwrap();
    assert_eq!(record.state, TaskState::WaitingInput, "{:?}", record.error);
    assert!(
        record
            .pending_approval()
            .unwrap()
            .detail
            .as_ref()
            .unwrap()
            .contains("fixture-private-command")
    );
    record
}

#[tokio::test]
async fn both_bridges_route_only_one_decision_and_keep_workspace_locked() {
    for cli in [CliId::Codex, CliId::Antigravity] {
        let h = setup(cli).await;
        let task = pending(&h, cli, 10).await;
        let blocked = h
            .client
            .start(&StartTaskRequest {
                cli_id: Some(cli),
                ..h.request("queued")
            })
            .await
            .unwrap();
        assert_eq!(blocked.state, TaskState::Queued);
        let response = ApprovalResponse {
            request_id: task.pending_approval().unwrap().request_id.clone(),
            decision: ApprovalDecision::ApproveOnce,
        };
        assert!(
            h.client
                .answer_approval(&blocked.id, &response)
                .await
                .is_err()
        );
        h.client.cancel(&blocked.id).await.unwrap();
        let deny = ApprovalResponse {
            decision: ApprovalDecision::Deny,
            ..response.clone()
        };
        let (a, b) = tokio::join!(
            h.client.answer_approval(&task.id, &response),
            h.client.answer_approval(&task.id, &deny)
        );
        assert_ne!(a.is_ok(), b.is_ok());
        let finished = h.finished(&task.id).await;
        assert_eq!(finished.state, TaskState::Succeeded, "{:?}", finished.error);
        let expected = match (cli, a.is_ok()) {
            (CliId::Codex, true) => "accept",
            (CliId::Codex, false) => "decline",
            (_, true) => "allow",
            (_, false) => "deny",
        };
        assert_eq!(finished.output, expected);
        assert_eq!(finished.approvals.len(), 1);
        assert!(
            !serde_json::to_string(&finished)
                .unwrap()
                .contains("fixture-private-command")
        );
        assert!(h.client.answer_approval(&task.id, &response).await.is_err());
        h.close().await;
    }
}

#[tokio::test]
async fn acp_cancellation_answers_the_pending_rpc() {
    let h = setup(CliId::Antigravity).await;
    let task = pending(&h, CliId::Antigravity, 10).await;
    h.client.cancel(&task.id).await.unwrap();
    assert_eq!(h.finished(&task.id).await.state, TaskState::Cancelled);
    assert_eq!(
        std::fs::read_to_string(h.workspace.join("cancellation-received")).unwrap(),
        "op"
    );
    h.close().await;
}

#[tokio::test]
async fn inactivity_warning_excludes_pending_approval_and_timeout_sends_cancel() {
    let h = setup(CliId::Antigravity).await;
    let mut settings = h.client.settings().await.unwrap();
    settings.task_inactivity_warning_secs = Some(1);
    h.client.save_settings(&settings).await.unwrap();
    let task = pending(&h, CliId::Antigravity, 2).await;
    let finished = h.finished(&task.id).await;
    assert_eq!(finished.error.as_deref(), Some("Task timed out"));
    assert!(h.workspace.join("cancellation-received").exists());
    let log = std::fs::read_to_string(h.dir.path().join("data/pivor.log")).unwrap();
    assert!(!log.contains("inactive_secs="));
    h.close().await;
}

#[tokio::test]
async fn cancellation_and_idle_timeout_close_pending_operations() {
    let h = setup(CliId::Codex).await;
    for cancel in [true, false] {
        let task = pending(&h, CliId::Codex, if cancel { 10 } else { 1 }).await;
        if cancel {
            h.client.cancel(&task.id).await.unwrap();
        }
        let finished = h.finished(&task.id).await;
        assert_eq!(
            finished.state,
            if cancel {
                TaskState::Cancelled
            } else {
                TaskState::Failed
            }
        );
        assert!(finished.approvals[0].decision.is_none() && finished.approvals[0].detail.is_none());
        assert!(
            h.client
                .answer_approval(
                    &task.id,
                    &ApprovalResponse {
                        request_id: task.approvals[0].request_id.clone(),
                        decision: ApprovalDecision::ApproveOnce
                    }
                )
                .await
                .is_err()
        );
    }
    h.close().await;
}

#[tokio::test]
async fn rejects_expanded_scope_and_wrong_turn() {
    for cli_id in [CliId::Codex, CliId::Antigravity] {
        let h = setup(cli_id).await;
        let task = h
            .client
            .start(&StartTaskRequest {
                cli_id: Some(cli_id),
                ..h.request("extra")
            })
            .await
            .unwrap();
        let finished = h.finished(&task.id).await;
        assert_eq!(
            finished.output,
            if cli_id == CliId::Codex {
                "decline"
            } else {
                "deny"
            }
        );
        assert!(finished.approvals.is_empty());
        let task = if cli_id == CliId::Codex {
            h.client.start(&h.request("mismatch")).await.unwrap()
        } else {
            h.client
                .start(&StartTaskRequest {
                    cli_id: Some(cli_id),
                    permission: Some(PermissionMode::ReadOnly),
                    ..h.request("review")
                })
                .await
                .unwrap()
        };
        let finished = h.finished(&task.id).await;
        assert!(finished.approvals.is_empty());
        if cli_id == CliId::Codex {
            assert_eq!(finished.state, TaskState::Failed)
        } else {
            assert_eq!(finished.output, "deny")
        }
        h.close().await;
    }
}

#[tokio::test]
async fn handles_out_of_order_responses_and_withdrawals() {
    let h = setup(CliId::Codex).await;
    for prompt in ["multiple", "withdraw"] {
        let started = h.client.start(&h.request(prompt)).await.unwrap();
        let task = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let task = h.client.task(&started.id).await.unwrap();
                if task.approvals.len() == 2 {
                    break task;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let first = ApprovalResponse {
            request_id: task.approvals[0].request_id.clone(),
            decision: ApprovalDecision::ApproveOnce,
        };
        let second = ApprovalResponse {
            request_id: task.approvals[1].request_id.clone(),
            decision: ApprovalDecision::Deny,
        };
        if prompt == "withdraw" {
            assert!(task.approvals[0].detail.is_none());
            assert!(h.client.answer_approval(&task.id, &first).await.is_err());
        }
        h.client.answer_approval(&task.id, &second).await.unwrap();
        if prompt == "multiple" {
            let remaining = h.client.task(&task.id).await.unwrap();
            assert_eq!(remaining.state, TaskState::WaitingInput);
            assert_eq!(
                remaining.pending_approval().unwrap().request_id,
                first.request_id
            );
            assert!(h.client.answer_approval(&task.id, &second).await.is_err());
            h.client.answer_approval(&task.id, &first).await.unwrap();
        }
        let finished = h.finished(&task.id).await;
        assert_eq!(finished.state, TaskState::Succeeded, "{:?}", finished.error);
        assert_eq!(
            finished.approvals[0].decision,
            (prompt == "multiple").then_some(first.decision)
        );
        assert_eq!(finished.approvals[1].decision, Some(second.decision));
    }
    h.close().await;
}

#[tokio::test]
async fn codex_requires_operation_results_and_only_offers_local_writable_diffs() {
    let h = setup(CliId::Codex).await;
    for prompt in ["no-result", "file"] {
        let started = h.client.start(&h.request(prompt)).await.unwrap();
        let task = h
            .client
            .wait(&WaitTaskRequest {
                task_id: started.id,
                timeout_secs: Some(5),
            })
            .await
            .unwrap();
        let approval = task.pending_approval().unwrap();
        if prompt == "file" {
            assert!(matches!(approval.kind, ApprovalKind::FileChange));
            assert!(approval.detail.as_deref().unwrap().contains("sample.txt"));
        }
        h.client
            .answer_approval(
                &task.id,
                &ApprovalResponse {
                    request_id: approval.request_id.clone(),
                    decision: ApprovalDecision::ApproveOnce,
                },
            )
            .await
            .unwrap();
        let finished = h.finished(&task.id).await;
        if prompt == "no-result" {
            assert_eq!(finished.state, TaskState::Failed);
            assert!(finished.error.unwrap().contains("operation result"));
        } else {
            assert_eq!(finished.state, TaskState::Succeeded);
        }
    }
    for (prompt, permission) in [
        ("review", PermissionMode::ReadOnly),
        ("file", PermissionMode::ReadOnly),
        ("outside", PermissionMode::AllowEdits),
    ] {
        let started = h
            .client
            .start(&StartTaskRequest {
                permission: Some(permission),
                ..h.request(prompt)
            })
            .await
            .unwrap();
        let finished = h.finished(&started.id).await;
        assert_eq!(finished.output, "decline");
        assert!(finished.approvals.is_empty());
    }
    h.close().await;
}

#[tokio::test]
async fn codex_passes_the_output_schema_through_an_interactive_turn() {
    let h = setup(CliId::Codex).await;
    let task = h.client.start(&StartTaskRequest {
        output_schema: Some(json!({"type":"object","properties":{"result":{"type":"string"}},"required":["result"],"additionalProperties":false})),
        ..h.request("schema")
    }).await.unwrap();
    let waiting = h
        .client
        .wait(&WaitTaskRequest {
            task_id: task.id.clone(),
            timeout_secs: Some(5),
        })
        .await
        .unwrap();
    let request_id = waiting.pending_approval().unwrap().request_id.clone();
    h.client
        .answer_approval(
            &task.id,
            &ApprovalResponse {
                request_id,
                decision: ApprovalDecision::Deny,
            },
        )
        .await
        .unwrap();
    let finished = h.finished(&task.id).await;
    assert_eq!(finished.state, TaskState::Succeeded, "{:?}", finished.error);
    assert_eq!(finished.output, r#"{"result":"decline"}"#);
    assert_eq!(finished.validation, Some(OutputValidation::Valid));
    h.close().await;
}

#[tokio::test]
async fn antigravity_interactive_mode_rejects_output_schema_before_dispatch() {
    let h = setup(CliId::Antigravity).await;
    let cli = h
        .client
        .clis()
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.config.id == CliId::Antigravity)
        .unwrap();
    assert!(!cli.capabilities.output_schema);
    let error = h
        .client
        .start(&StartTaskRequest {
            cli_id: Some(CliId::Antigravity),
            output_schema: Some(json!({"type":"object"})),
            ..h.request("review")
        })
        .await
        .unwrap_err();
    assert_eq!(error.code, "unsupported_capability");
    assert!(h.client.tasks().await.unwrap().is_empty());
    h.close().await;
}

#[tokio::test]
async fn antigravity_interactive_approval_keeps_domain_drafts_and_snapshots_only_roots() {
    let h = setup(CliId::Antigravity).await;
    let mut settings = h.client.settings().await.unwrap();
    let index = settings
        .clis
        .iter()
        .position(|cli| cli.id == CliId::Antigravity)
        .unwrap();
    let roots = ["extra-approval-cache", "extra-approval-output"].map(|name| {
        let directory = h.dir.path().join(name);
        std::fs::create_dir(&directory).unwrap();
        directory
    });
    settings.clis[index].antigravity_sandbox = AntigravitySandboxConfig {
        allowed_domains: vec!["DRAFT.EXAMPLE".into()],
        writable_roots: roots
            .iter()
            .map(|root| root.to_string_lossy().into_owned())
            .collect(),
    };
    let saved = h.client.save_settings(&settings).await.unwrap();
    let task = pending(&h, CliId::Antigravity, 10).await;
    let expected = roots.map(|root| root.canonicalize().unwrap().to_string_lossy().into_owned());
    assert_eq!(
        fixture_arguments(&h.workspace),
        [
            "acp",
            "--stdio",
            "--sandbox",
            "--add-dir",
            &expected[0],
            "--add-dir",
            &expected[1],
        ]
    );
    let context = task.permission_context.as_ref().unwrap();
    assert!(!context.auto_review);
    assert_eq!(
        context.antigravity_sandbox,
        Some(AntigravitySandboxSummary {
            allowed_domain_count: 0,
            writable_root_count: 2,
        })
    );
    assert_eq!(
        saved.clis[index].antigravity_sandbox.allowed_domains,
        ["draft.example"]
    );
    assert_eq!(
        h.client.settings().await.unwrap().clis[index].antigravity_sandbox,
        saved.clis[index].antigravity_sandbox
    );
    h.client.cancel(&task.id).await.unwrap();
    h.finished(&task.id).await;
    h.close().await;
}

#[tokio::test]
async fn approval_is_opt_in_and_unsupported_clis_cannot_enable_it() {
    let h = Harness::new().await;
    for status in h.client.clis().await.unwrap() {
        assert!(!status.config.interactive_approval);
        let supported = matches!(
            status.config.id,
            CliId::Codex | CliId::Antigravity | CliId::Deepseek | CliId::Zcode
        );
        assert_eq!(status.capabilities.interactive_approval, supported);
        if !supported {
            let mut settings = h.client.settings().await.unwrap();
            settings
                .clis
                .iter_mut()
                .find(|a| a.id == status.config.id)
                .unwrap()
                .interactive_approval = true;
            assert_eq!(
                h.client.save_settings(&settings).await.unwrap_err().code,
                "unsupported_capability"
            );
        }
    }
    h.close().await;
}

#[tokio::test]
async fn zcode_reviews_native_operations_once_and_resumes_the_same_session() {
    let h = setup(CliId::Zcode).await;
    for (scenario, decision, expected, kind) in [
        (
            "zcode-review",
            ApprovalDecision::ApproveOnce,
            "allow",
            ApprovalKind::FileChange,
        ),
        (
            "zcode-review",
            ApprovalDecision::Deny,
            "deny",
            ApprovalKind::FileChange,
        ),
        #[cfg(unix)]
        (
            "zcode-command",
            ApprovalDecision::ApproveOnce,
            "allow",
            ApprovalKind::Command,
        ),
    ] {
        let file = h.workspace.join("probe.txt");
        let _ = std::fs::remove_file(&file);
        let started = h
            .client
            .start(&StartTaskRequest {
                cli_id: Some(CliId::Zcode),
                ..h.request(scenario)
            })
            .await
            .unwrap();
        assert!(started.interactive_approval && started.wait_command.is_none());
        let task = h
            .client
            .wait(&WaitTaskRequest {
                task_id: started.id,
                timeout_secs: Some(5),
            })
            .await
            .unwrap();
        assert_eq!(task.state, TaskState::WaitingInput, "{:?}", task.error);
        let approval = task.pending_approval().unwrap();
        assert_eq!(
            std::mem::discriminant(&approval.kind),
            std::mem::discriminant(&kind)
        );
        let detail = approval.detail.as_deref().unwrap();
        assert!(detail.contains("probe.txt") && detail.contains("requires approval"));
        assert_eq!(
            task.permission_context
                .as_ref()
                .unwrap()
                .native_mode
                .as_deref(),
            Some("build")
        );
        let response = ApprovalResponse {
            request_id: approval.request_id.clone(),
            decision,
        };
        h.client.answer_approval(&task.id, &response).await.unwrap();
        let finished = h.finished(&task.id).await;
        assert_eq!(finished.state, TaskState::Succeeded, "{:?}", finished.error);
        assert_eq!(finished.output, expected);
        assert_eq!(finished.approvals.len(), 1);
        assert_eq!(finished.approvals[0].decision, Some(decision));
        assert!(finished.approvals[0].detail.is_none());
        assert_eq!(
            file.exists(),
            scenario == "zcode-review" && expected == "allow"
        );
        assert_eq!(finished.resolved_model.as_deref(), Some("fixture-zcode"));
        assert_eq!(finished.resolved_reasoning_effort.as_deref(), Some("high"));
        assert!(
            !serde_json::to_string(&finished)
                .unwrap()
                .contains("fixture-private-command")
        );
        let resumed = h
            .client
            .resume(&ResumeTaskRequest {
                permission: Some(PermissionMode::ReadOnly),
                ..h.continuation(&task.id, "zcode-resume")
            })
            .await
            .unwrap();
        let resumed = h.finished(&resumed.id).await;
        assert_eq!(resumed.state, TaskState::Succeeded, "{:?}", resumed.error);
        assert_eq!(resumed.provider_session_id, finished.provider_session_id);
        assert_eq!(resumed.output, "same session");
        assert_eq!(
            resumed.permission_context.unwrap().native_mode.as_deref(),
            Some("plan")
        );
    }
    h.close().await;
}

#[tokio::test]
async fn zcode_overrides_the_native_model_with_explicit_or_default_reasoning() {
    let h = setup(CliId::Zcode).await;
    for (model, effort, expected_model, expected_effort) in [
        (Some("GLM-5.4"), None, "GLM-5.4", "max"),
        (Some("GLM-5.4"), Some("high"), "GLM-5.4", "high"),
        (None, Some("high"), "fixture-zcode", "high"),
    ] {
        let started = h
            .client
            .start(&StartTaskRequest {
                cli_id: Some(CliId::Zcode),
                model: model.map(str::to_owned),
                reasoning_effort: effort.map(str::to_owned),
                ..h.request("zcode-model")
            })
            .await
            .unwrap();
        let task = h.finished(&started.id).await;
        assert_eq!(task.state, TaskState::Succeeded, "{:?}", task.error);
        assert_eq!(task.output, "selected model");
        assert_eq!(task.resolved_model.as_deref(), Some(expected_model));
        assert_eq!(
            task.resolved_reasoning_effort.as_deref(),
            Some(expected_effort)
        );
    }
    h.close().await;
}

#[tokio::test]
async fn zcode_rejects_unbound_and_out_of_scope_operations_without_asking() {
    let h = setup(CliId::Zcode).await;
    let link_target = h.dir.path().join("link-target.txt");
    std::fs::write(&link_target, "outside workspace").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(h.dir.path(), h.workspace.join("link")).unwrap();
        std::fs::hard_link(&link_target, h.workspace.join("hardlink.txt")).unwrap();
    }
    for scenario in [
        "zcode-plan",
        "zcode-outside",
        "zcode-wrong-session",
        "zcode-wrong-turn",
        "zcode-wrong-tool",
        "zcode-wrong-input",
        "zcode-wrong-reason",
        "zcode-always-only",
        "zcode-allow-updates",
        "zcode-duplicate-option",
        "zcode-no-notice",
        "zcode-no-notice-no-retry",
        "zcode-shell-outside",
        "zcode-shell-compound",
        "zcode-shell-unsandboxed",
        #[cfg(unix)]
        "zcode-symlink",
        #[cfg(unix)]
        "zcode-hardlink",
    ] {
        let started = h
            .client
            .start(&StartTaskRequest {
                cli_id: Some(CliId::Zcode),
                permission: (scenario == "zcode-plan").then_some(PermissionMode::ReadOnly),
                ..h.request(scenario)
            })
            .await
            .unwrap();
        let task = h.finished(&started.id).await;
        assert_eq!(
            task.state,
            TaskState::Succeeded,
            "{scenario}: {:?}",
            task.error
        );
        assert_eq!(task.output, "deny", "{scenario}");
        assert!(task.approvals.is_empty(), "{scenario}");
    }
    assert!(!h.workspace.join("probe.txt").exists() && !h.dir.path().join("outside.txt").exists());
    assert_eq!(
        std::fs::read_to_string(link_target).unwrap(),
        "outside workspace"
    );
    h.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn zcode_revalidates_the_reviewed_path_when_the_user_answers() {
    let h = setup(CliId::Zcode).await;
    let task = pending_request(
        &h,
        &StartTaskRequest {
            cli_id: Some(CliId::Zcode),
            ..h.request("zcode-review")
        },
    )
    .await;
    let outside = h.dir.path().join("outside.txt");
    std::fs::write(&outside, "unchanged").unwrap();
    std::os::unix::fs::symlink(&outside, h.workspace.join("probe.txt")).unwrap();
    let error = h
        .client
        .answer_approval(
            &task.id,
            &ApprovalResponse {
                request_id: task.pending_approval().unwrap().request_id.clone(),
                decision: ApprovalDecision::ApproveOnce,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, "approval_closed");
    let task = h.finished(&task.id).await;
    assert_eq!(task.state, TaskState::Succeeded, "{:?}", task.error);
    assert_eq!(task.output, "deny");
    assert_eq!(std::fs::read_to_string(outside).unwrap(), "unchanged");
    h.close().await;
}

#[tokio::test]
async fn zcode_stops_and_denies_pending_operations_when_cancelled() {
    let h = setup(CliId::Zcode).await;
    let task = pending_request(
        &h,
        &StartTaskRequest {
            cli_id: Some(CliId::Zcode),
            ..h.request("zcode-review")
        },
    )
    .await;
    h.client.cancel(&task.id).await.unwrap();
    let task = h.finished(&task.id).await;
    assert_eq!(task.state, TaskState::Cancelled, "{:?}", task.error);
    assert!(task.pending_approval().is_none());
    assert!(!h.workspace.join("probe.txt").exists());
    assert_eq!(
        std::fs::read_to_string(h.workspace.join("fixture-zcode-stopped")).unwrap(),
        "stop"
    );
    assert_eq!(
        std::fs::read_to_string(h.workspace.join("fixture-zcode-cancel-reply")).unwrap(),
        "deny"
    );
    h.close().await;
}

#[tokio::test]
async fn zcode_requires_tool_results_and_keeps_native_failures() {
    let h = setup(CliId::Zcode).await;
    let task = pending_request(
        &h,
        &StartTaskRequest {
            cli_id: Some(CliId::Zcode),
            ..h.request("zcode-no-result")
        },
    )
    .await;
    h.client
        .answer_approval(
            &task.id,
            &ApprovalResponse {
                request_id: task.pending_approval().unwrap().request_id.clone(),
                decision: ApprovalDecision::ApproveOnce,
            },
        )
        .await
        .unwrap();
    let task = h.finished(&task.id).await;
    assert_eq!(task.state, TaskState::Failed);
    assert!(task.error.unwrap().contains("operation result"));
    let started = h
        .client
        .start(&StartTaskRequest {
            cli_id: Some(CliId::Zcode),
            ..h.request("zcode-failure")
        })
        .await
        .unwrap();
    let failed = h.finished(&started.id).await;
    assert_eq!(failed.state, TaskState::Failed);
    assert!(failed.error.unwrap().contains("fixture model failure"));
    h.close().await;
}

#[tokio::test]
async fn stateless_http_directs_review_to_the_desktop_without_exposing_details() {
    let h = setup(CliId::Codex).await;
    let discovery: Discovery =
        serde_json::from_slice(&std::fs::read(h.dir.path().join("data/runtime.json")).unwrap())
            .unwrap();
    let http = reqwest::Client::new();
    let call = async |id: u32, name: &str, arguments: Value| {
        let version = "2026-07-28";
        let meta = json!({"io.modelcontextprotocol/protocolVersion":version,"io.modelcontextprotocol/clientInfo":{"name":"fixture","version":"1"},"io.modelcontextprotocol/clientCapabilities":{"elicitation":{"form":{}}}});
        let response = http.post(format!("{}/mcp",discovery.endpoint))
            .bearer_auth(&discovery.mcp_token)
            .header("Accept", "application/json, text/event-stream")
            .header("Mcp-Method", "tools/call")
            .header("Mcp-Name", name)
            .header("Mcp-Protocol-Version", version)
            .json(&json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"_meta":meta,"name":name,"arguments":arguments}}))
            .send().await.unwrap().error_for_status().unwrap().text().await.unwrap();
        assert!(!response.contains("fixture-private-command"));
        let data = response
            .lines()
            .filter_map(|s| s.strip_prefix("data:"))
            .find(|s| s.contains("jsonrpc"))
            .unwrap_or(&response);
        let frame: Value = serde_json::from_str(data).unwrap();
        assert!(frame.get("error").is_none(), "{frame}");
        frame["result"]["structuredContent"].clone()
    };
    let start = call(1, "task_start", json!(h.request("review"))).await;
    let id = start["id"].as_str().unwrap();
    let waiting = call(
        2,
        "task_wait",
        json!({"task_id":id,"timeout_secs":3,"response_mode":"compact"}),
    )
    .await;
    assert_eq!(waiting["state"], "waiting_input");
    assert_eq!(waiting["next"], "review_in_pivor");
    let task = h.client.task(id).await.unwrap();
    h.client
        .answer_approval(
            id,
            &ApprovalResponse {
                request_id: task.pending_approval().unwrap().request_id.clone(),
                decision: ApprovalDecision::Deny,
            },
        )
        .await
        .unwrap();
    assert_eq!(h.finished(id).await.output, "decline");
    h.close().await;
}

#[tokio::test]
async fn mcp_routes_modern_legacy_and_desktop_decisions_without_exposing_a_tool() {
    use pivor_service::mcp::{Backend, PivorMcp};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let h = setup(CliId::Codex).await;
    let agent_id = AgentId("agt_reviewer".into());
    let mut settings = h.client.settings().await.unwrap();
    settings.agents.push(AgentConfig {
        id: agent_id.clone(),
        name: "Reviewer".into(),
        cli_id: CliId::Codex,
        enabled: true,
        description: None,
        model: None,
        reasoning_effort: None,
        permission: None,
        worktree: None,
        instructions: None,
    });
    h.client.save_settings(&settings).await.unwrap();
    for (name, legacy) in [
        ("codex-mcp-client", false),
        ("fixture", true),
        ("antigravity-client", false),
        ("no-form", false),
        ("malformed", false),
        ("lost-reply", false),
        ("replayed", false),
    ] {
        let (server, client) = tokio::io::duplex(131072);
        let service = PivorMcp::new(Backend::Remote(h.client.clone()));
        let worker = tokio::spawn(async move {
            service
                .serve(server)
                .await
                .unwrap()
                .waiting()
                .await
                .unwrap()
        });
        let (read, mut write) = tokio::io::split(client);
        let mut lines = BufReader::new(read).lines();
        let info = json!({"name":name,"version":"v1.0.0"});
        let capabilities = if name == "no-form" {
            json!({"elicitation":{"url":{}}})
        } else {
            json!({"elicitation":{"form":{}}})
        };
        let meta = json!({"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":info,"io.modelcontextprotocol/clientCapabilities":capabilities});
        let mut exchange = async |mut request: Value| -> Value {
            if !legacy {
                request["params"]["_meta"] = meta.clone();
            }
            request["jsonrpc"] = "2.0".into();
            write
                .write_all(format!("{request}\n").as_bytes())
                .await
                .unwrap();
            let line = tokio::time::timeout(Duration::from_secs(5), lines.next_line())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            let frame: Value = serde_json::from_str(&line).unwrap();
            assert!(frame.get("error").is_none(), "{frame}");
            frame
        };
        if legacy {
            exchange(json!({"id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","clientInfo":info,"capabilities":capabilities}})).await;
        } else {
            exchange(json!({"id":1,"method":"server/discover","params":{}})).await;
        }
        let mut request = h.request("review");
        if name == "codex-mcp-client" {
            request.cli_id = None;
            request.agent_id = Some(agent_id.clone());
        }
        let original = if name == "replayed" {
            request.caller = Some("fixture".into());
            request.idempotency_key = Some("original-dispatch".into());
            let task = h.client.start(&request).await.unwrap();
            assert_eq!(task.dispatch_created, Some(true));
            Some(task)
        } else {
            None
        };
        let start=exchange(json!({"id":2,"method":"tools/call","params":{"name":"task_start","arguments":request}})).await;
        let id = start["result"]["structuredContent"]["id"].as_str().unwrap();
        if let Some(original) = original {
            assert_eq!(id, original.id);
            assert_eq!(
                start["result"]["structuredContent"]["dispatch_created"],
                false
            );
        }
        let mut params = json!({"name":"task_wait","arguments":{"task_id":id,"timeout_secs":3,"response_mode":"compact"}});
        let reply = exchange(json!({"id":3,"method":"tools/call","params":params})).await;
        let task = h.client.task(id).await.unwrap();
        let approval = task.pending_approval().unwrap();
        if legacy {
            assert_eq!(reply["method"], "elicitation/create");
            assert!(
                reply["params"]["message"]
                    .as_str()
                    .unwrap()
                    .starts_with(&format!("Pivor · Codex · {id}\n"))
            );
            let result = exchange(json!({"id":reply["id"],"result":{"action":"decline"}})).await;
            assert_eq!(result["id"], 3);
        } else if matches!(name, "no-form" | "malformed" | "lost-reply" | "replayed") {
            let reply = if matches!(name, "no-form" | "replayed") {
                reply
            } else {
                assert_eq!(reply["result"]["resultType"], "input_required");
                if name == "malformed" {
                    params["requestState"] = reply["result"]["requestState"].clone();
                    params["inputResponses"] =
                        json!({(approval.request_id.clone()):{"action":"accept"}});
                }
                exchange(json!({"id":4,"method":"tools/call","params":params})).await
            };
            let compact = &reply["result"]["structuredContent"];
            assert_eq!(compact["state"], "waiting_input");
            assert_eq!(compact["next"], "review_in_pivor");
            assert!(!reply.to_string().contains("fixture-private-command"));
            h.client
                .answer_approval(
                    id,
                    &ApprovalResponse {
                        request_id: approval.request_id.clone(),
                        decision: ApprovalDecision::Deny,
                    },
                )
                .await
                .unwrap();
        } else {
            let form = &reply["result"];
            assert_eq!(form["resultType"], "input_required");
            let message = form["inputRequests"][&approval.request_id]["params"]["message"]
                .as_str()
                .unwrap();
            let executor = if name == "codex-mcp-client" {
                "Reviewer · Codex"
            } else {
                "Codex"
            };
            assert!(message.starts_with(&format!("Pivor · {executor} · {id}\n")));
            assert!(message.contains("fixture-private-command"));
            params["requestState"] = form["requestState"].clone();
            params["inputResponses"] = json!({(approval.request_id.clone()):{"action":"accept","content":{"decision":"approve_once"}}});
            let result = exchange(json!({"id":4,"method":"tools/call","params":params})).await;
            assert_eq!(result["result"]["structuredContent"]["state"], "succeeded");
        }
        let finished = h.finished(id).await;
        assert_eq!(
            finished.output,
            if matches!(name, "codex-mcp-client" | "antigravity-client") {
                "accept"
            } else {
                "decline"
            }
        );
        drop(write);
        drop(lines);
        worker.await.unwrap();
    }
    h.close().await;
}

#[tokio::test]
async fn deepseek_acp_approval_resume_cancellation_and_cross_channel_rejection() {
    let h = setup(CliId::Deepseek).await;
    let started = h
        .client
        .start(&StartTaskRequest {
            cli_id: Some(CliId::Deepseek),
            timeout_secs: Some(10),
            ..h.request("review")
        })
        .await
        .unwrap();
    assert!(started.wait_command.is_none() && started.interactive_approval);
    assert_eq!(
        started.permission_context.unwrap().native_mode.as_deref(),
        Some("read-only + ask")
    );
    let waiting = h
        .client
        .wait(&WaitTaskRequest {
            task_id: started.id.clone(),
            timeout_secs: Some(5),
        })
        .await
        .unwrap();
    assert_eq!(
        waiting.state,
        TaskState::WaitingInput,
        "{:?}",
        waiting.error
    );
    let request_id = waiting.pending_approval().unwrap().request_id.clone();
    h.client
        .answer_approval(
            &started.id,
            &ApprovalResponse {
                request_id,
                decision: ApprovalDecision::ApproveOnce,
            },
        )
        .await
        .unwrap();
    let finished = h.finished(&started.id).await;
    assert_eq!(finished.state, TaskState::Succeeded, "{:?}", finished.error);
    assert_eq!(finished.output, "allow");
    assert_eq!(finished.approvals.len(), 1);
    assert!(finished.provider_session_id.is_some());

    let resumed = h
        .client
        .resume(&ResumeTaskRequest {
            task_id: finished.id.clone(),
            prompt: "resumed".into(),
            permission: None,
            model: None,
            reasoning_effort: None,
            files: None,
            caller: None,
            output_schema: None,
            idempotency_key: Some("deepseek-acp-resume".into()),
            timeout_secs: Some(10),
        })
        .await
        .unwrap();
    let resumed_done = h.finished(&resumed.id).await;
    assert_eq!(
        resumed_done.state,
        TaskState::Succeeded,
        "{:?}",
        resumed_done.error
    );
    assert_eq!(resumed_done.output, "resumed");

    let mut settings = h.client.settings().await.unwrap();
    settings
        .clis
        .iter_mut()
        .find(|a| a.id == CliId::Deepseek)
        .unwrap()
        .interactive_approval = false;
    h.client.save_settings(&settings).await.unwrap();
    let acp_to_headless = h
        .client
        .resume(&ResumeTaskRequest {
            task_id: resumed_done.id.clone(),
            prompt: "cross".into(),
            permission: None,
            model: None,
            reasoning_effort: None,
            files: None,
            caller: None,
            output_schema: None,
            idempotency_key: Some("deepseek-acp-to-headless".into()),
            timeout_secs: Some(10),
        })
        .await
        .unwrap_err();
    assert_eq!(acp_to_headless.code, "deepseek_channel_mismatch");

    let headless = h
        .client
        .start(&StartTaskRequest {
            cli_id: Some(CliId::Deepseek),
            ..h.request("headless")
        })
        .await
        .unwrap();
    let headless_done = h.finished(&headless.id).await;
    assert_eq!(headless_done.state, TaskState::Succeeded);

    let mut settings = h.client.settings().await.unwrap();
    settings
        .clis
        .iter_mut()
        .find(|a| a.id == CliId::Deepseek)
        .unwrap()
        .interactive_approval = true;
    h.client.save_settings(&settings).await.unwrap();
    let headless_to_acp = h
        .client
        .resume(&ResumeTaskRequest {
            task_id: headless_done.id.clone(),
            prompt: "cross".into(),
            permission: None,
            model: None,
            reasoning_effort: None,
            files: None,
            caller: None,
            output_schema: None,
            idempotency_key: Some("deepseek-headless-to-acp".into()),
            timeout_secs: Some(10),
        })
        .await
        .unwrap_err();
    assert_eq!(headless_to_acp.code, "deepseek_channel_mismatch");

    let cancelling = h
        .client
        .start(&StartTaskRequest {
            cli_id: Some(CliId::Deepseek),
            timeout_secs: Some(10),
            ..h.request("review")
        })
        .await
        .unwrap();
    let pending_cancel = h
        .client
        .wait(&WaitTaskRequest {
            task_id: cancelling.id.clone(),
            timeout_secs: Some(5),
        })
        .await
        .unwrap();
    assert_eq!(pending_cancel.state, TaskState::WaitingInput);
    h.client.cancel(&cancelling.id).await.unwrap();
    let cancelled = h.finished(&cancelling.id).await;
    assert_eq!(cancelled.state, TaskState::Cancelled);
    h.close().await;
}

#[cfg(unix)]
async fn deepseek_scenario(h: &Harness, variables: &str) {
    use std::os::unix::fs::PermissionsExt;

    let launcher = h.dir.path().join("dsh-scenario");
    let fixture = env!("CARGO_BIN_EXE_pivor-test-agent").replace('\'', "'\\''");
    std::fs::write(
        &launcher,
        format!("#!/bin/sh\n{variables}\nexec '{fixture}' \"$@\"\n"),
    )
    .unwrap();
    std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut settings = h.client.settings().await.unwrap();
    settings
        .clis
        .iter_mut()
        .find(|cli| cli.id == CliId::Deepseek)
        .unwrap()
        .executable = launcher.to_string_lossy().into_owned();
    h.client.save_settings(&settings).await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn deepseek_acp_bash_approval_and_denial() {
    check_deepseek_bash_approval_and_denial("", true).await;
    check_deepseek_bash_approval_and_denial("export PIVOR_FIXTURE_DSH_ACP_TOOL_REGISTRY=1", false)
        .await;
}

#[cfg(unix)]
async fn check_deepseek_bash_approval_and_denial(profile: &str, has_description: bool) {
    let h = setup(CliId::Deepseek).await;
    deepseek_scenario(
        &h,
        &format!("export PIVOR_FIXTURE_DSH_ACP_TOOL=bash\n{profile}"),
    )
    .await;
    for (decision, output) in [
        (ApprovalDecision::ApproveOnce, "allow"),
        (ApprovalDecision::Deny, "deny"),
    ] {
        let waiting = pending(&h, CliId::Deepseek, 10).await;
        let approval = waiting.pending_approval().unwrap();
        assert!(matches!(approval.kind, ApprovalKind::Command));
        let (_, arguments) = approval
            .detail
            .as_deref()
            .unwrap()
            .split_once('\n')
            .unwrap();
        let arguments: serde_json::Value = serde_json::from_str(arguments).unwrap();
        assert!(arguments["workdir"].is_string());
        assert_eq!(arguments.get("description").is_some(), has_description);
        h.client
            .answer_approval(
                &waiting.id,
                &ApprovalResponse {
                    request_id: approval.request_id.clone(),
                    decision,
                },
            )
            .await
            .unwrap();
        let finished = h.finished(&waiting.id).await;
        assert_eq!(finished.state, TaskState::Succeeded, "{:?}", finished.error);
        assert_eq!(finished.output, output);
        assert_eq!(finished.approvals[0].decision, Some(decision));
        assert!(finished.approvals[0].detail.is_none());
    }
    h.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn deepseek_acp_automatically_rejects_read_only_escalation_and_full_access() {
    let h = setup(CliId::Deepseek).await;
    for (variables, permission) in [
        (
            "export PIVOR_FIXTURE_DSH_ACP_TOOL=bash",
            PermissionMode::ReadOnly,
        ),
        (
            "export PIVOR_FIXTURE_DSH_ACP_TOOL=bash PIVOR_FIXTURE_DSH_ACP_PERMISSION=full-access",
            PermissionMode::AllowEdits,
        ),
    ] {
        deepseek_scenario(&h, variables).await;
        let task = h
            .client
            .start(&StartTaskRequest {
                cli_id: Some(CliId::Deepseek),
                permission: Some(permission),
                ..h.request("Run the fixture")
            })
            .await
            .unwrap();
        let finished = h.finished(&task.id).await;
        assert_eq!(finished.state, TaskState::Succeeded, "{:?}", finished.error);
        assert_eq!(finished.output, "deny");
        assert!(finished.approvals.is_empty());
    }
    h.close().await;
}

#[cfg(unix)]
async fn approve_deepseek_tool(h: &Harness, waiting: &TaskRecord) {
    h.client
        .answer_approval(
            &waiting.id,
            &ApprovalResponse {
                request_id: waiting.pending_approval().unwrap().request_id.clone(),
                decision: ApprovalDecision::ApproveOnce,
            },
        )
        .await
        .unwrap();
}

#[cfg(unix)]
async fn assert_deepseek_stop_unconfirmed(h: &Harness, finished: &TaskRecord) {
    assert_eq!(
        finished.state,
        TaskState::Interrupted,
        "{:?}",
        finished.error
    );
    assert_eq!(
        finished.failure.as_ref().unwrap().code.as_deref(),
        Some("deepseek_stop_unconfirmed")
    );
    assert!(finished.approvals[0].detail.is_none());
    let status = h.client.service_status().await.unwrap();
    assert!(
        status
            .recent_tasks
            .iter()
            .any(|task| { task.id == finished.id && task.stop_unconfirmed })
    );
    assert_eq!(
        h.client
            .resume(&h.continuation(&finished.id, "resume"))
            .await
            .unwrap_err()
            .code,
        "session_outcome_unknown"
    );
    super::handoff::rejected(
        &h.client,
        &super::handoff::review(finished),
        "session_outcome_unknown",
    )
    .await;
}

#[cfg(unix)]
#[tokio::test]
async fn deepseek_acp_interruption_with_unresolved_approved_tool_blocks_resume_and_handoff() {
    let h = setup(CliId::Deepseek).await;
    for (scenario, error) in [
        ("missing-update", "reporting the operation result"),
        ("invalid-frame", "requires JSON-RPC 2.0"),
        ("eof", "output closed before the session finished"),
        ("crash", "output closed before the session finished"),
    ] {
        deepseek_scenario(
            &h,
            &format!(
                "export PIVOR_FIXTURE_DSH_ACP_TOOL=bash PIVOR_FIXTURE_DSH_ACP_RESULT={scenario}"
            ),
        )
        .await;
        let waiting = pending(&h, CliId::Deepseek, 10).await;
        approve_deepseek_tool(&h, &waiting).await;
        let finished = h.finished(&waiting.id).await;
        assert_deepseek_stop_unconfirmed(&h, &finished).await;
        assert!(finished.error.as_deref().unwrap().contains(error));
        let preview = wait_for_cleanup_preview(&h.client, 1).await;
        h.client
            .cleanup_history(&CleanupHistoryRequest {
                before: preview.before,
            })
            .await
            .unwrap();
    }
    h.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn deepseek_acp_cancellation_waits_for_native_tool_cleanup() {
    let h = setup(CliId::Deepseek).await;
    for (scenario, state) in [
        ("slow", TaskState::Cancelled),
        ("stall", TaskState::Interrupted),
    ] {
        deepseek_scenario(&h, &format!(
            "export PIVOR_FIXTURE_DSH_ACP_TOOL=bash PIVOR_FIXTURE_DSH_ACP_RESULT=on-cancel PIVOR_FIXTURE_DSH_ACP_TURN=cancelled PIVOR_FIXTURE_DSH_ACP_CANCEL={scenario}"
        )).await;
        let waiting = pending(&h, CliId::Deepseek, 10).await;
        approve_deepseek_tool(&h, &waiting).await;
        let cancel_started = tokio::time::Instant::now();
        h.client.cancel(&waiting.id).await.unwrap();
        let finished = h.finished(&waiting.id).await;
        assert_eq!(finished.state, state, "{:?}", finished.error);
        assert!(cancel_started.elapsed() >= Duration::from_millis(3500));
        assert!(finished.approvals[0].detail.is_none());
        if scenario == "slow" {
            assert_eq!(finished.exit_code, Some(0));
            assert!(finished.error.is_none());
        } else {
            assert!(cancel_started.elapsed() >= Duration::from_secs(6));
            assert_eq!(
                finished.failure.as_ref().unwrap().category,
                TaskFailureCategory::Interrupted
            );
            assert_deepseek_stop_unconfirmed(&h, &finished).await;
        }
    }
    h.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn deepseek_unconfirmed_write_keeps_directory_locked_until_history_cleanup() {
    let h = setup(CliId::Deepseek).await;
    let mut settings = h.client.settings().await.unwrap();
    settings.max_concurrent_tasks = 1;
    settings.restrict_workspaces = false;
    settings.clis[0].permission = PermissionMode::AllowEdits;
    h.client.save_settings(&settings).await.unwrap();
    let nested = h.workspace.join("nested");
    let other = h.dir.path().join("other-workspace");
    std::fs::create_dir(&nested).unwrap();
    std::fs::create_dir(&other).unwrap();
    deepseek_scenario(
        &h,
        "export PIVOR_FIXTURE_DSH_ACP_TOOL=bash PIVOR_FIXTURE_DSH_ACP_RESULT=eof",
    )
    .await;
    let waiting = pending(&h, CliId::Deepseek, 10).await;
    let writer = h.request("same-directory writer");
    let blocked = h.client.start(&writer).await.unwrap();
    assert_eq!(blocked.state, TaskState::Queued);
    let nested_writer = h
        .client
        .start(&StartTaskRequest {
            cwd: nested.to_string_lossy().into_owned(),
            ..writer.clone()
        })
        .await
        .unwrap();
    approve_deepseek_tool(&h, &waiting).await;
    let finished = h.finished(&waiting.id).await;
    assert_deepseek_stop_unconfirmed(&h, &finished).await;
    let other_writer = h
        .client
        .start(&StartTaskRequest {
            cwd: other.to_string_lossy().into_owned(),
            ..writer.clone()
        })
        .await
        .unwrap();
    assert_eq!(
        h.finished(&other_writer.id).await.state,
        TaskState::Succeeded
    );
    let reader = h
        .client
        .start(&StartTaskRequest {
            permission: Some(PermissionMode::ReadOnly),
            ..h.request("same-directory reader")
        })
        .await
        .unwrap();
    assert_eq!(h.finished(&reader.id).await.state, TaskState::Succeeded);
    settings = h.client.settings().await.unwrap();
    settings.allow_concurrent_directory_writes = true;
    h.client.save_settings(&settings).await.unwrap();
    for id in [&blocked.id, &nested_writer.id] {
        let task = h.client.task(id).await.unwrap();
        assert_eq!(task.state, TaskState::Queued);
        assert_eq!(
            task.queue_wait_reason,
            Some(QueueWaitReason::DirectoryConflict)
        );
        h.client.cancel(id).await.unwrap();
        assert_eq!(h.finished(id).await.state, TaskState::Cancelled);
    }

    h.client.shutdown().await.unwrap();
    h.server.await.unwrap().unwrap();
    let data = h.dir.path().join("data");
    let server = tokio::spawn(pivor_service::serve(data.clone()));
    let client = connect(&data).await;
    let h = Harness {
        client,
        server,
        ..h
    };
    let blocked = h.client.start(&writer).await.unwrap();
    assert_eq!(blocked.state, TaskState::Queued);
    assert_eq!(
        blocked.queue_wait_reason,
        Some(QueueWaitReason::DirectoryConflict)
    );
    let preview = wait_for_cleanup_preview(&h.client, 5).await;
    let result = h
        .client
        .cleanup_history(&CleanupHistoryRequest {
            before: preview.before,
        })
        .await
        .unwrap();
    assert_eq!(result.removed_tasks, 5);
    assert_eq!(h.finished(&blocked.id).await.state, TaskState::Succeeded);
    h.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn deepseek_unconfirmed_worktree_is_protected_from_cleanup() {
    let h = setup(CliId::Deepseek).await;
    initialize_git_repository(&h.workspace);
    let mut settings = h.client.settings().await.unwrap();
    settings.clis[0].permission = PermissionMode::AllowEdits;
    h.client.save_settings(&settings).await.unwrap();
    deepseek_scenario(
        &h,
        "export PIVOR_FIXTURE_DSH_ACP_TOOL=bash PIVOR_FIXTURE_DSH_ACP_RESULT=eof",
    )
    .await;
    let waiting = pending_request(
        &h,
        &StartTaskRequest {
            cli_id: Some(CliId::Deepseek),
            worktree: Some(true),
            ..h.request("review")
        },
    )
    .await;
    approve_deepseek_tool(&h, &waiting).await;
    let finished = h.finished(&waiting.id).await;
    assert_deepseek_stop_unconfirmed(&h, &finished).await;
    let status = h
        .client
        .session_worktree(&finished.session_id)
        .await
        .unwrap();
    assert!(status.exists);
    assert!(status.cleanup_blocked.is_some());
    assert_eq!(
        h.client
            .cleanup_session_worktree(
                &finished.session_id,
                &CleanupWorktreeRequest {
                    force: Some(true),
                    delete_branch: Some(true),
                }
            )
            .await
            .unwrap_err()
            .code,
        "session_busy"
    );
    assert!(std::path::Path::new(finished.worktree_path.as_deref().unwrap()).is_dir());

    let independent = h
        .client
        .start(&StartTaskRequest {
            worktree: Some(true),
            ..h.request("independent worktree")
        })
        .await
        .unwrap();
    let independent = h.finished(&independent.id).await;
    assert_eq!(independent.state, TaskState::Succeeded);
    assert_ne!(independent.worktree_path, finished.worktree_path);
    h.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn deepseek_acp_rpc_failures_are_redacted_through_handoff() {
    let h = setup(CliId::Deepseek).await;
    deepseek_scenario(
        &h,
        "export PIVOR_FIXTURE_DSH_ACP_TOOL=bash PIVOR_FIXTURE_DSH_ACP_CLOSE=fail",
    )
    .await;
    let waiting = pending(&h, CliId::Deepseek, 10).await;
    h.client
        .answer_approval(
            &waiting.id,
            &ApprovalResponse {
                request_id: waiting.pending_approval().unwrap().request_id.clone(),
                decision: ApprovalDecision::ApproveOnce,
            },
        )
        .await
        .unwrap();
    let failed = h.finished(&waiting.id).await;
    assert_eq!(failed.state, TaskState::Failed);
    assert_eq!(
        failed.error.as_deref(),
        Some("Harness ACP reported an internal error")
    );
    let failure = failed.failure.as_ref().unwrap();
    assert_eq!(failure.code.as_deref(), Some("-32603"));
    assert_eq!(failure.category, TaskFailureCategory::Protocol);
    assert!(
        !serde_json::to_string(&failed)
            .unwrap()
            .contains("fixture-private-")
    );
    let mut handoff = super::handoff::review(&failed);
    handoff.include_output = Some(true);
    handoff.include_steps = Some(true);
    super::handoff::handoff(&h, &handoff).await;
    let arguments = fixture_arguments(&h.workspace);
    let prompt = arguments.last().unwrap();
    assert!(
        prompt.contains("Harness ACP reported an internal error"),
        "{prompt}"
    );
    assert!(!prompt.contains("fixture-private-"), "{prompt}");
    h.close().await;
}
