use crate::{
    connections::Connections,
    executables::ExecutableEnvironment,
    mcp::{MCP_TOOL_NAMES, agent_list_matches_contract, tools_match_contract},
    storage::Store,
};
use pivor_core::*;
use rmcp::{ServiceExt, model::CallToolRequestParams};
use serde_json::Value;
use std::{process::Stdio, sync::Arc, time::Duration};
use tokio::sync::OwnedMutexGuard;

pub(crate) const PROTOCOL_EVIDENCE: &str = "protocol-v5";

pub async fn enrich(store: &Store, clients: &mut [McpClientStatus]) -> Result<(), ApiError> {
    for client in clients {
        client.diagnostics = store
            .mcp_diagnostics(client.id, client.config_key.clone())
            .await?;
    }
    Ok(())
}

pub async fn record_connection(
    store: &Store,
    mut event: McpConnectionEvent,
) -> Result<(), ApiError> {
    if !matches!(event.transport.as_str(), "stdio" | "http")
        || event.client_name.len() > 256
        || event.client_version.len() > 256
        || event.config_key.as_ref().is_some_and(|key| key.len() > 64)
        || (event.client_id.is_some() && (event.transport != "stdio" || event.config_key.is_none()))
    {
        return Err(ApiError::new(
            "invalid_connection",
            "Invalid connection record fields",
        ));
    }
    event
        .client_name
        .retain(|character| !character.is_control());
    event
        .client_version
        .retain(|character| !character.is_control());
    let record = McpConnectionRecord {
        event,
        connected_at: crate::now(),
    };
    store
        .save_mcp_evidence(
            "connection",
            record.event.client_id,
            record.event.config_key.as_deref().unwrap_or(""),
            &record,
        )
        .await
}

pub async fn check(
    store: &Store,
    data_dir: std::path::PathBuf,
    settings: Settings,
    request: DiagnoseMcpRequest,
    environment: Arc<ExecutableEnvironment>,
    guard: OwnedMutexGuard<()>,
) -> Result<(McpClientStatus, OwnedMutexGuard<()>), ApiError> {
    let expected = request.clone();
    let directory = data_dir.clone();
    let configuration = settings.clone();
    let target_environment = environment.clone();
    let (server, guard) = crate::service_log::spawn_blocking(move || {
        let (_, server) = Connections::new(directory, target_environment)?
            .diagnostic_target(&configuration, &expected)?;
        Ok::<_, ApiError>((server, guard))
    })
    .await
    .map_err(crate::internal)??;
    let checked = protocol_check(server).await;
    let (mut client, guard) = crate::service_log::spawn_blocking(move || {
        let (client, _) =
            Connections::new(data_dir, environment)?.diagnostic_target(&settings, &request)?;
        Ok::<_, ApiError>((client, guard))
    })
    .await
    .map_err(crate::internal)??;
    store
        .save_mcp_evidence(
            PROTOCOL_EVIDENCE,
            Some(client.id),
            client.config_key.as_deref().unwrap(),
            &checked,
        )
        .await?;
    client.diagnostics = store
        .mcp_diagnostics(client.id, client.config_key.clone())
        .await?;
    Ok((client, guard))
}

async fn protocol_check(server: Value) -> McpProtocolCheck {
    let result = probe(&server, Duration::from_secs(10)).await;
    McpProtocolCheck {
        checked_at: crate::now(),
        passed: result.is_ok(),
        detail: result.err().unwrap_or_else(|| {
            format!(
                "Initialization, discovery of {} tools, cli_list and agent_list passed",
                MCP_TOOL_NAMES.len()
            )
        }),
    }
}

async fn probe(server: &Value, timeout: Duration) -> Result<(), String> {
    let mut child = tokio::process::Command::new(server["command"].as_str().unwrap())
        .args(
            server["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|arg| arg.as_str().unwrap()),
        )
        .env("PIVOR_MCP_DIAGNOSTIC", "1")
        .env_remove("PIVOR_PARENT_TASK_ID")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("Could not start the MCP bridge: {error}"))?;
    let transport = (child.stdout.take().unwrap(), child.stdin.take().unwrap());
    let checked = tokio::time::timeout(timeout, async {
        let service =
            ().serve(transport)
                .await
                .map_err(|error| format!("MCP initialization failed: {error}"))?;
        let result = async {
            let tools = service
                .list_all_tools()
                .await
                .map_err(|error| format!("Tool discovery failed: {error}"))?;
            if !tools_match_contract(&tools) {
                return Err("The tool list does not match the current contract. Check the bridge and service versions".into());
            }
            let queried = service
                .call_tool(CallToolRequestParams::new("cli_list"))
                .await
                .map_err(|error| format!("cli_list query failed: {error}"))?;
            let clis = tool_json(queried).and_then(|value| serde_json::from_value::<Vec<CliStatus>>(value).ok());
            if clis.as_ref().is_none_or(|clis| {
                    clis.len() != CliId::ALL.len()
                        || CliId::ALL.iter().any(|id| {
                            clis.iter().filter(|cli| cli.config.id == *id).count() != 1
                        })
                })
            {
                return Err("cli_list did not return a valid list of CLIs".into());
            }
            let agents = service
                .call_tool(CallToolRequestParams::new("agent_list"))
                .await
                .map_err(|error| format!("agent_list query failed: {error}"))?;
            if !tool_json(agents).is_some_and(agent_list_matches_contract) {
                return Err("agent_list did not return valid agents with unique IDs and supported CLIs".into());
            }
            Ok(())
        }
        .await;
        let _ = service.cancel().await;
        result
    })
    .await
    .unwrap_or_else(|_| Err("The MCP check timed out after 10 seconds. Check the service status and try again".into()));
    let _ = child.kill().await;
    let _ = child.wait().await;
    checked
}

fn tool_json(response: rmcp::model::CallToolResult) -> Option<Value> {
    if response.is_error == Some(true) {
        return None;
    }
    response.structured_content.or_else(|| {
        response.content.iter().find_map(|content| {
            content
                .as_text()
                .and_then(|text| serde_json::from_str(&text.text).ok())
        })
    })
}

#[cfg(test)]
mod tests;
