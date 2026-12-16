use anyhow::{Context, Result, bail, ensure};
use pivor_core::{CliId, CliStatus, MAX_OUTPUT_BYTES, PermissionMode, TaskState};
use pivor_service::mcp::{agent_list_matches_contract, tools_match_contract};
use rmcp::{Peer, ServiceExt, model::CallToolRequestParams, service::RoleClient};
use serde_json::{Value, json};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    process::Command,
    time::{Instant, timeout_at},
};

const READY_MARKER: &str = "PIVOR_READY";

pub(super) async fn run(data_dir: &Path, cwd: Option<String>) -> Result<()> {
    let timeout = Duration::from_secs(if cwd.is_some() { 120 } else { 25 });
    let deadline = Instant::now() + timeout;
    let mut child = Command::new(std::env::current_exe()?)
        .arg("--data-dir")
        .arg(data_dir)
        .arg("mcp")
        .env("PIVOR_MCP_DIAGNOSTIC", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("Could not start the stdio MCP bridge")?;
    let transport = (child.stdout.take().unwrap(), child.stdin.take().unwrap());
    check(transport, cwd, deadline)
        .await
        .with_context(|| format!("MCP self-check failed ({}s total limit)", timeout.as_secs()))?;
    let status = timeout_at(deadline, child.wait())
        .await
        .context("MCP self-check timed out waiting for the stdio bridge to exit")??;
    ensure!(
        status.success(),
        "The stdio MCP bridge exited with {status}"
    );
    Ok(())
}

async fn check(
    transport: (
        impl AsyncRead + Send + Unpin + 'static,
        impl AsyncWrite + Send + Unpin + 'static,
    ),
    cwd: Option<String>,
    deadline: Instant,
) -> Result<()> {
    timeout_at(deadline, async {
        let service = ().serve(transport).await.context("MCP initialization failed")?;
        let tools = service
            .list_tools(None)
            .await
            .context("MCP tool discovery failed")?;
        ensure!(
            tools_match_contract(&tools.tools),
            "The MCP tool list does not match the current contract"
        );
        println!("{}", serde_json::to_string_pretty(&tools)?);

        let clis = call_tool(service.peer(), "cli_list", json!({})).await?;
        let clis: Vec<CliStatus> =
            serde_json::from_value(clis).context("MCP cli_list returned an invalid CLI list")?;
        ensure!(
            clis.len() == CliId::ALL.len()
                && CliId::ALL.iter().all(|id| clis
                    .iter()
                    .filter(|cli| cli.config.id == *id)
                    .count()
                    == 1),
            "MCP cli_list did not return all supported CLIs"
        );
        let agents = call_tool(service.peer(), "agent_list", json!({})).await?;
        ensure!(
            agent_list_matches_contract(agents),
            "MCP agent_list must return agents with unique IDs and supported CLIs"
        );
        eprintln!("MCP protocol, cli_list and agent_list passed");

        if let Some(cwd) = cwd {
            check_task(service.peer(), cwd).await?;
        }
        service.cancel().await?;
        Ok(())
    })
    .await
    .context("MCP self-check timed out")?
}

async fn check_task(peer: &Peer<RoleClient>, cwd: String) -> Result<()> {
    let started = call_tool(
        peer,
        "task_start",
        json!({
            "cli_id": CliId::Codex,
            "cwd": cwd,
            "permission": PermissionMode::ReadOnly,
            "worktree": false,
            "prompt": format!("Reply with {READY_MARKER} only."),
            "timeout_secs": 60,
            "response_mode": "compact",
        }),
    )
    .await?;
    let id = started["id"]
        .as_str()
        .filter(|id| !id.trim().is_empty())
        .context("MCP task_start did not return a task ID")?;
    let mut state = task_state(&started, "task_start")?;
    while !state.is_terminal() {
        ensure!(
            state != TaskState::WaitingInput,
            "The read-only MCP test task {id} unexpectedly requires input"
        );
        let waited = call_tool(
            peer,
            "task_wait",
            json!({"task_id": id, "timeout_secs": 50, "response_mode": "compact"}),
        )
        .await?;
        state = task_state(&waited, "task_wait")?;
    }

    let mut output = String::new();
    loop {
        let offset = output.len() as u64;
        let result = call_tool(
            peer,
            "task_result",
            json!({"task_id": id, "offset": offset, "limit": MAX_OUTPUT_BYTES, "response_mode": "compact"}),
        )
        .await?;
        let state = task_state(&result, "task_result")?;
        ensure!(
            state == TaskState::Succeeded,
            "The MCP test task {id} ended with state {state:?}. See the task result above"
        );
        ensure!(
            result["output_incomplete"].as_bool() == Some(false),
            "MCP task_result could not confirm that the final answer is complete"
        );
        ensure!(
            result["output_offset"].as_u64() == Some(offset),
            "MCP task_result returned an unexpected output offset"
        );
        output.push_str(
            result["output"]
                .as_str()
                .context("MCP task_result did not return an answer")?,
        );
        let end = output.len() as u64;
        let total = result["output_total_bytes"]
            .as_u64()
            .context("MCP task_result did not return the total answer length")?;
        match result.get("output_next_offset") {
            None if end == total => break,
            Some(next) if next.as_u64() == Some(end) && offset < end && end < total => {}
            _ => bail!("MCP task_result returned inconsistent output pagination"),
        }
    }

    let answer = output.trim();
    ensure!(
        !answer.is_empty(),
        "The MCP test task returned an empty answer"
    );
    eprintln!("The MCP test task returned an answer");
    ensure!(
        answer == READY_MARKER,
        "The MCP test task did not return exactly {READY_MARKER}"
    );
    eprintln!("MCP test marker verified");
    Ok(())
}

async fn call_tool(peer: &Peer<RoleClient>, name: &'static str, arguments: Value) -> Result<Value> {
    let response = peer
        .call_tool(
            CallToolRequestParams::new(name).with_arguments(serde_json::from_value(arguments)?),
        )
        .await
        .with_context(|| format!("MCP {name} request failed"))?;
    println!("{}", serde_json::to_string_pretty(&response)?);
    ensure!(
        response.is_error != Some(true),
        "MCP {name} returned a tool error. See the result above"
    );
    response
        .structured_content
        .or_else(|| {
            response.content.iter().find_map(|block| {
                block
                    .as_text()
                    .and_then(|text| serde_json::from_str(&text.text).ok())
            })
        })
        .with_context(|| format!("MCP {name} did not return JSON content"))
}

fn task_state(response: &Value, name: &str) -> Result<TaskState> {
    let state = response
        .get("state")
        .with_context(|| format!("MCP {name} did not return a task state"))?;
    serde_json::from_value(state.clone())
        .with_context(|| format!("MCP {name} returned an invalid task state"))
}

#[cfg(test)]
mod tests;
