use super::*;
use pivor_core::Settings;
use pivor_service::mcp::MCP_TOOL_NAMES;
use rmcp::{
    ServerHandler,
    model::*,
    service::{RequestContext, RoleServer},
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

type ToolReplies = VecDeque<(&'static str, Option<CallToolResult>)>;

struct MockMcp(Arc<Mutex<ToolReplies>>);

impl ServerHandler for MockMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(
            MCP_TOOL_NAMES
                .iter()
                .map(|&name| Tool::new_with_raw(name, None, JsonObject::new()))
                .collect(),
        ))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let (name, reply) = self
            .0
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected tool call");
        assert_eq!(request.name, name);
        match reply {
            Some(reply) => Ok(reply.into()),
            None => std::future::pending().await,
        }
    }
}

fn cli_list() -> CallToolResult {
    CallToolResult::structured(json!(
        Settings::default()
            .clis
            .into_iter()
            .map(|config| json!({
                "config": config,
                "available": false,
                "detail": "fixture",
                "capabilities": {
                    "structured_output": false,
                    "cancellation": false,
                    "resume": false,
                    "interactive_approval": false,
                    "model_override": false,
                    "reasoning_override": false,
                    "reasoning_efforts": [],
                },
            }))
            .collect::<Vec<_>>()
    ))
}

async fn mock_check(cwd: Option<String>, replies: ToolReplies, timeout: Duration) -> Result<()> {
    let replies = Arc::new(Mutex::new(replies));
    let mock = MockMcp(replies.clone());
    let (client, server) = tokio::io::duplex(16 * 1024);
    let server = tokio::spawn(async move { mock.serve(server).await.unwrap().waiting().await });
    let result = check(tokio::io::split(client), cwd, Instant::now() + timeout).await;
    server.abort();
    assert!(
        replies.lock().unwrap().is_empty(),
        "unconsumed tool replies"
    );
    result
}

#[tokio::test]
async fn mcp_check_rejects_cli_list_errors_without_dispatching() {
    let deadline = Duration::from_secs(2);
    mock_check(
        None,
        [
            ("cli_list", Some(cli_list())),
            ("agent_list", Some(CallToolResult::structured(json!([])))),
        ]
        .into(),
        deadline,
    )
    .await
    .unwrap();
    let error = mock_check(
        None,
        [(
            "cli_list",
            Some(CallToolResult::structured_error(json!({"code": "offline"}))),
        )]
        .into(),
        deadline,
    )
    .await
    .unwrap_err();
    assert!(
        error.to_string().contains("cli_list returned a tool error"),
        "{error:#}"
    );
}

#[tokio::test]
async fn mcp_check_rejects_invalid_agent_lists() {
    let agent = json!({
        "agent_id":"agt_a", "name":"Review", "cli_id":"codex", "available":true,
        "permission":"read_only", "permission_limit":"allow_edits", "has_instructions":false
    });
    let mut unknown = agent.clone();
    unknown["cli_id"] = json!("unknown");
    let mut blank = agent.clone();
    blank["agent_id"] = json!(" ");
    for list in [
        json!([agent, agent]),
        json!([unknown]),
        json!([blank]),
        json!({}),
    ] {
        let error = mock_check(
            None,
            [
                ("cli_list", Some(cli_list())),
                ("agent_list", Some(CallToolResult::structured(list))),
            ]
            .into(),
            Duration::from_secs(2),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("agent_list"));
    }
    mock_check(
        None,
        [
            ("cli_list", Some(cli_list())),
            (
                "agent_list",
                Some(CallToolResult::structured(json!([agent]))),
            ),
        ]
        .into(),
        Duration::from_secs(2),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn mcp_check_rejects_wait_errors_and_missing_state_and_times_out() {
    let directory = tempfile::tempdir().unwrap();
    let cwd = directory.path().to_string_lossy().into_owned();
    for (reply, expected) in [
        (
            Some(CallToolResult::structured_error(
                json!({"state": "succeeded"}),
            )),
            "task_wait returned a tool error",
        ),
        (
            Some(CallToolResult::structured(json!({"id": "fixture"}))),
            "task_wait did not return a task state",
        ),
        (None, "MCP self-check timed out"),
    ] {
        let error = mock_check(
            Some(cwd.clone()),
            [
                ("cli_list", Some(cli_list())),
                ("agent_list", Some(CallToolResult::structured(json!([])))),
                (
                    "task_start",
                    Some(CallToolResult::structured(
                        json!({"id": "fixture", "state": "queued"}),
                    )),
                ),
                ("task_wait", reply),
            ]
            .into(),
            Duration::from_secs(1),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains(expected), "{error:#}");
    }
}

#[tokio::test]
async fn mcp_check_validates_all_pages_and_requires_complete_output() {
    let directory = tempfile::tempdir().unwrap();
    let cwd = directory.path().to_string_lossy().into_owned();
    let first_page = CallToolResult::structured(json!({
        "state": "succeeded",
        "output": "PIVOR_READY",
        "output_incomplete": false,
        "output_offset": 0,
        "output_next_offset": 11,
        "output_total_bytes": 12,
    }));
    for (second_page, expected) in [
        (json!({"output": "\n", "output_incomplete": false}), None),
        (
            json!({"output": "!", "output_incomplete": false}),
            Some("did not return exactly PIVOR_READY"),
        ),
        (
            json!({"output": "\n", "output_incomplete": true}),
            Some("could not confirm that the final answer is complete"),
        ),
    ] {
        let mut second_page = second_page;
        second_page["state"] = json!("succeeded");
        second_page["output_offset"] = json!(11);
        second_page["output_total_bytes"] = json!(12);
        let result = mock_check(
            Some(cwd.clone()),
            [
                ("cli_list", Some(cli_list())),
                ("agent_list", Some(CallToolResult::structured(json!([])))),
                (
                    "task_start",
                    Some(CallToolResult::structured(
                        json!({"id": "fixture", "state": "succeeded"}),
                    )),
                ),
                ("task_result", Some(first_page.clone())),
                ("task_result", Some(CallToolResult::structured(second_page))),
            ]
            .into(),
            Duration::from_secs(2),
        )
        .await;
        if let Some(expected) = expected {
            let error = result.unwrap_err();
            assert!(error.to_string().contains(expected), "{error:#}");
        } else {
            result.unwrap();
        }
    }
}
