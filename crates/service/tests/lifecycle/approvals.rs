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
    let started = h
        .client
        .start(&StartTaskRequest {
            cli_id: Some(cli_id),
            timeout_secs: Some(timeout),
            ..h.request("review")
        })
        .await
        .unwrap();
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
async fn approval_is_opt_in_and_unsupported_clis_cannot_enable_it() {
    let h = Harness::new().await;
    for status in h.client.clis().await.unwrap() {
        assert!(!status.config.interactive_approval);
        let supported = matches!(status.config.id, CliId::Codex | CliId::Antigravity);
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
