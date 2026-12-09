use anyhow::{Context, Result, ensure};
use pivor_client::ServiceClient;
use pivor_core::*;
use pivor_service::mcp::tools_match_contract;
use rmcp::{RoleClient, ServiceExt, model::CallToolRequestParams, service::RunningService};
use serde_json::{Value, json};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::process::{Child, Command};

const INITIAL_SOURCE: &str = "export function sum(a, b) {\n  return a - b\n}\n";
const NUMBER_TESTS: &str = r#"import assert from 'node:assert/strict'
import test from 'node:test'
import { sum } from './sum.mjs'

test('adds numbers', () => {
  assert.equal(sum(2, 3), 5)
  assert.equal(sum(-2, 3), 1)
  assert.equal(sum(0, 0), 0)
  assert.equal(sum(1.5, 2.5), 4)
})
"#;
const TYPE_TESTS: &str = r#"import assert from 'node:assert/strict'
import test from 'node:test'
import { sum } from './sum.mjs'

test('rejects non-numbers', () => {
  for (const value of ['2', null, undefined, true, {}, []]) {
    assert.throws(() => sum(value, 1), TypeError)
    assert.throws(() => sum(1, value), TypeError)
  }
})
"#;
const FINITE_TESTS: &str = r#"import assert from 'node:assert/strict'
import test from 'node:test'
import { sum } from './sum.mjs'

test('rejects non-finite numbers', () => {
  for (const value of [NaN, Infinity, -Infinity]) {
    assert.throws(() => sum(value, 1), RangeError)
    assert.throws(() => sum(1, value), RangeError)
  }
})
"#;

fn spawn_server(root: &Path) -> Result<Child> {
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join("service.log"))?;
    Ok(Command::new(env!("CARGO_BIN_EXE_pivor"))
        .arg("--data-dir")
        .arg(root.join("data"))
        .arg("serve")
        .env("PIVOR_CLIENT_HOME", root.join("clients"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
        .kill_on_drop(true)
        .spawn()?)
}

async fn connect(root: &Path, server: &mut Child) -> Result<ServiceClient> {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(status) = server.try_wait()? {
                anyhow::bail!("The isolated service exited early: {status}. See service.log");
            }
            if let Ok(client) = ServiceClient::discover(&root.join("data")).await {
                return Ok(client);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .context("The isolated service did not start in time. See service.log")?
}

async fn tool(
    mcp: &RunningService<RoleClient, ()>,
    name: &'static str,
    arguments: Value,
) -> Result<Value> {
    let response = mcp
        .call_tool(
            CallToolRequestParams::new(name).with_arguments(
                arguments
                    .as_object()
                    .context("Tool arguments must be an object")?
                    .clone(),
            ),
        )
        .await?;
    ensure!(
        response.is_error != Some(true),
        "{name} failed: {response:?}"
    );
    response
        .structured_content
        .context("MCP did not return structured content")
}

async fn finished(
    mcp: &RunningService<RoleClient, ()>,
    root: &Path,
    name: &str,
    started: Value,
    timeout_secs: u32,
) -> Result<TaskRecord> {
    let started: TaskRecord = serde_json::from_value(started)?;
    println!("{name}: {}", started.id);
    let task = tokio::time::timeout(Duration::from_secs(u64::from(timeout_secs) + 30), async {
        loop {
            let task: TaskRecord = serde_json::from_value(
                tool(
                    mcp,
                    "task_wait",
                    json!({"task_id": started.id, "timeout_secs": 20}),
                )
                .await?,
            )?;
            if task.state.is_terminal() {
                return Ok::<_, anyhow::Error>(task);
            }
            println!("{name}: {:?}", task.state);
        }
    })
    .await
    .context("Timed out waiting for the test task")??;
    std::fs::write(
        root.join(format!("{name}.json")),
        serde_json::to_vec_pretty(&task)?,
    )?;
    ensure!(
        task.state == TaskState::Succeeded,
        "{name} did not succeed: {:?}, {}",
        task.state,
        task.error.as_deref().unwrap_or("Check the task events")
    );
    let result: TaskRecord =
        serde_json::from_value(tool(mcp, "task_result", json!({"task_id": task.id})).await?)?;
    ensure!(
        result.output == task.output,
        "The wait result differs from the final result"
    );
    Ok(result)
}

async fn check_files(
    node: &std::ffi::OsStr,
    root: &Path,
    tests: &[(&str, &str)],
    name: &str,
    should_pass: bool,
) -> Result<()> {
    let workspace = root.join("workspace with spaces");
    for (file, expected) in tests {
        ensure!(
            std::fs::read_to_string(workspace.join(file))? == *expected,
            "The acceptance test was modified: {file}"
        );
    }
    let output = tokio::time::timeout(
        Duration::from_secs(30),
        Command::new(node)
            .arg("--test")
            .args(tests.iter().map(|(file, _)| file))
            .current_dir(&workspace)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("The independent test run timed out")??;
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::write(root.join(format!("{name}.txt")), &text)?;
    ensure!(
        output.status.success() == should_pass,
        "The test result differed from expectations. See {name}.txt"
    );
    ensure!(
        should_pass || text.contains("ERR_ASSERTION"),
        "The test did not produce the expected assertion failure"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "Runs a real Agent with an existing login and modifies an isolated temporary repository"]
async fn real_agent_writes_resumes_and_restarts() -> Result<()> {
    let cli_id: CliId = serde_json::from_value(json!(
        std::env::var("PIVOR_TEST_AGENT").unwrap_or_else(|_| "codex".into())
    ))?;
    let timeout_secs: u32 = std::env::var("PIVOR_TEST_TIMEOUT_SECS")
        .unwrap_or_else(|_| "180".into())
        .parse()?;
    ensure!(
        (1..=3600).contains(&timeout_secs),
        "The test timeout must be between 1 and 3600 seconds"
    );
    let node = std::env::var_os("PIVOR_TEST_NODE").unwrap_or_else(|| "node".into());
    let root = tempfile::Builder::new()
        .prefix("pivor-agent-acceptance-")
        .tempdir()?
        .keep()
        .canonicalize()?;
    println!("Test directory: {}", root.display());
    let workspace = root.join("workspace with spaces");
    std::fs::create_dir(&workspace)?;
    ensure!(
        Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(&workspace)
            .status()
            .await?
            .success(),
        "Could not initialize the isolated repository"
    );
    std::fs::write(workspace.join("sum.mjs"), INITIAL_SOURCE)?;
    std::fs::write(workspace.join("sum.test.mjs"), NUMBER_TESTS)?;
    let mut tests = vec![("sum.test.mjs", NUMBER_TESTS)];
    check_files(&node, &root, &tests, "baseline", false).await?;
    let mut server = spawn_server(&root)?;
    let client = connect(&root, &mut server).await?;
    let mut settings = Settings {
        restrict_workspaces: true,
        workspaces: vec![workspace.to_string_lossy().into_owned()],
        ..Default::default()
    };
    for agent in &mut settings.agents {
        agent.enabled = agent.id == cli_id;
        if agent.enabled {
            agent.permission = PermissionMode::AllowEdits;
            if let Ok(executable) = std::env::var("PIVOR_TEST_EXECUTABLE") {
                agent.executable = executable;
            }
            agent.model = std::env::var("PIVOR_TEST_MODEL").ok();
        }
    }
    client.save_settings(&settings).await?;
    let status = client
        .agents()
        .await?
        .into_iter()
        .find(|agent| agent.config.id == cli_id)
        .context("The selected Agent was not found")?;
    ensure!(status.available, "Agent unavailable: {}", status.detail);
    let mut bridge = Command::new(env!("CARGO_BIN_EXE_pivor"))
        .arg("--data-dir")
        .arg(root.join("data"))
        .arg("mcp")
        .env_remove("PIVOR_PARENT_TASK_ID")
        .env("PIVOR_MCP_DIAGNOSTIC", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()?;
    let mut mcp = ().serve((bridge.stdout.take().unwrap(), bridge.stdin.take().unwrap())).await?;
    let marker = format!(
        "PIVOR_CONTEXT_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    );
    let result: Result<()> = async {
        ensure!(tools_match_contract(&mcp.list_tools(Default::default()).await?.tools), "The MCP tools do not match the contract");
        let first_request = json!({
            "cli_id": cli_id,
            "cwd": workspace,
            "prompt": format!("This is a Pivor integration test that makes real edits. Fix numeric addition in sum(a, b) in sum.mjs. Edit only sum.mjs, leave the tests intact, and do not add files or comments. Run node --test sum.test.mjs. Remember the context marker {marker} and include it in your final reply without writing it to a file. More instructions will follow in the same session."),
            "timeout_secs": timeout_secs,
            "idempotency_key": "acceptance-round-1"
        });
        let started = tool(&mcp, "task_start", first_request.clone()).await?;
        let first = finished(&mcp, &root, "round-1", started, timeout_secs).await?;
        ensure!(first.output.contains(&marker), "The first turn omitted the context marker");
        ensure!(first.provider_session_id.is_some(), "The first turn did not return a native session ID");
        ensure!(std::fs::read_to_string(workspace.join("sum.mjs"))? != INITIAL_SOURCE, "The source file was not modified");
        check_files(&node, &root, &tests, "round-1-tests", true).await?;
        let repeated: TaskRecord = serde_json::from_value(tool(&mcp, "task_start", first_request).await?)?;
        ensure!(repeated.id == first.id, "The idempotent retry created a duplicate task");

        std::fs::write(workspace.join("types.test.mjs"), TYPE_TESTS)?;
        tests.push(("types.test.mjs", TYPE_TESTS));
        let started = tool(&mcp, "task_resume", json!({
            "task_id": first.id,
            "prompt": "Continue editing sum.mjs. Accept only number values for a and b, throw a TypeError if either argument has a different type, and keep numeric addition correct. Edit only sum.mjs, leave the tests intact, and do not add files or comments. Run node --test sum.test.mjs types.test.mjs. Include the context marker from the first turn in your final reply without reading session files or writing the marker to a file.",
            "timeout_secs": timeout_secs,
            "idempotency_key": "acceptance-round-2"
        })).await?;
        let second = finished(&mcp, &root, "round-2", started, timeout_secs).await?;
        ensure!(second.parent_task_id.as_deref() == Some(first.id.as_str()), "The resumed task is not linked to the previous turn");
        ensure!(second.session_id == first.session_id && second.provider_session_id == first.provider_session_id, "Resuming switched sessions");
        ensure!(second.output.contains(&marker), "The resumed task omitted the context marker");
        check_files(&node, &root, &tests, "round-2-tests", true).await?;

        let instance = client.health().await?.instance_id;
        client.shutdown().await?;
        ensure!(tokio::time::timeout(Duration::from_secs(15), server.wait()).await??.success(), "The isolated service did not stop cleanly");
        server = spawn_server(&root)?;
        let restarted = connect(&root, &mut server).await?;
        ensure!(restarted.health().await?.instance_id != instance, "The service instance ID did not change");
        let sessions: SessionList = serde_json::from_value(tool(&mcp, "session_list", json!({"cwd": workspace, "cli_id": cli_id})).await?)?;
        ensure!(sessions.sessions.len() == 1, "The session list is incomplete after the service restart");
        let session = &sessions.sessions[0];
        ensure!(session.id == first.session_id && session.latest_task_id == second.id && session.task_count == 2, "The session lost its task links after the service restart");
        let detail: SessionDetail = serde_json::from_value(tool(&mcp, "session_get", json!({"session_id": session.id})).await?)?;
        ensure!(detail.tasks.len() == 2 && detail.tasks[0].id == first.id && detail.tasks[1].id == second.id, "The session turn history is incomplete");

        std::fs::write(workspace.join("finite.test.mjs"), FINITE_TESTS)?;
        tests.push(("finite.test.mjs", FINITE_TESTS));
        let started = tool(&mcp, "task_resume", json!({
            "task_id": session.latest_task_id,
            "prompt": "Continue editing sum.mjs. Keep the previous type checks and throw a RangeError if either number is NaN, Infinity, or -Infinity. Continue adding finite numbers normally. Edit only sum.mjs, leave the tests intact, and do not add files or comments. Run node --test sum.test.mjs types.test.mjs finite.test.mjs. Include the context marker from the first turn in your final reply without reading session files or writing the marker to a file.",
            "timeout_secs": timeout_secs,
            "idempotency_key": "acceptance-round-3"
        })).await?;
        let third = finished(&mcp, &root, "round-3", started, timeout_secs).await?;
        ensure!(third.parent_task_id.as_deref() == Some(second.id.as_str()), "The task resumed after restart is not linked to the latest turn");
        ensure!(third.session_id == first.session_id && third.provider_session_id == first.provider_session_id, "Resuming after restart switched sessions");
        ensure!(third.output.contains(&marker), "The task resumed after restart omitted the context marker");
        check_files(&node, &root, &tests, "round-3-tests", true).await?;
        println!("Three live edit rounds, independent tests, idempotency, session discovery, and resuming after service restart all passed");
        Ok(())
    }.await;

    let bridge_close = mcp.close_with_timeout(Duration::from_secs(5)).await;
    let shutdown = client.shutdown().await;
    let server_exit = tokio::time::timeout(Duration::from_secs(15), server.wait()).await;
    let bridge_exit = tokio::time::timeout(Duration::from_secs(5), bridge.wait()).await;
    let cleanup: Result<()> = (|| {
        ensure!(
            bridge_close?.is_some(),
            "The MCP connection did not close cleanly"
        );
        shutdown?;
        ensure!(
            server_exit??.success(),
            "The isolated service did not exit cleanly"
        );
        ensure!(
            bridge_exit??.success(),
            "The MCP bridge did not exit cleanly"
        );
        Ok(())
    })();
    std::fs::write(
        root.join("report.json"),
        serde_json::to_vec_pretty(&json!({
            "cli_id": cli_id,
            "executable": status.resolved_path,
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "passed": result.is_ok() && cleanup.is_ok(),
            "error": result.as_ref().err().map(|error| format!("{error:#}")),
            "cleanup_error": cleanup.as_ref().err().map(|error| format!("{error:#}")),
            "workspace": workspace
        }))?,
    )?;
    result?;
    cleanup?;
    Ok(())
}
