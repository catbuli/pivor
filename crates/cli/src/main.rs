use clap::{Parser, Subcommand};
use pivor_client::updates::{UpdateTarget, apply_cli_update, check_for_updates};
use pivor_client::{ServiceClient, app_log, default_data_dir};
use pivor_core::*;
use pivor_service::mcp::tools_match_contract;
use rmcp::ServiceExt;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "pivor",
    version,
    about = "Dispatch tasks to local Agent CLIs through a single MCP server"
)]
struct Cli {
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    #[command(about = "Run the local service in the foreground")]
    Serve {
        #[arg(long, hide = true)]
        desktop: bool,
    },
    #[command(
        about = "Print the resolved data directory and CLI executable without starting the service"
    )]
    Paths,
    #[command(about = "Connect the stdio MCP bridge to an already running Pivor service")]
    Mcp {
        #[arg(long, value_parser = ["codex", "antigravity", "zcode", "deepseek", "hermes", "claude"], help = "Client identifier included in the installed configuration")]
        client: Option<String>,
    },
    #[command(about = "Scan for MCP clients and install Pivor")]
    Connect {
        #[arg(long, help = "Scan only and print the results as JSON")]
        scan: bool,
        #[arg(long, value_parser = ["codex", "antigravity", "zcode", "deepseek", "hermes", "claude"], help = "Select a client directly. If omitted, choose interactively")]
        client: Option<String>,
        #[arg(long, help = "Replace an existing pivor configuration if it differs")]
        replace: bool,
        #[arg(long, requires = "client", conflicts_with_all = ["scan", "check"], value_name = "ABSOLUTE_FILE", help = "Confirm the exact config_path reviewed in connect --scan")]
        confirm_config: Option<String>,
        #[arg(long, requires = "client", conflicts_with_all = ["scan", "replace"], help = "Check the client's MCP configuration and protocol without dispatching an Agent task")]
        check: bool,
    },
    #[command(about = "Check the service connection and supported CLIs")]
    Doctor,
    #[command(about = "Read or replace the JSON configuration")]
    Settings {
        #[arg(
            long,
            help = "Save a JSON file edited from the current settings output"
        )]
        file: Option<PathBuf>,
    },
    #[command(about = "List the 100 most recent tasks")]
    Tasks,
    #[command(about = "Find Agent sessions with pagination")]
    Sessions {
        #[arg(long, help = "Match the absolute working directory exactly")]
        cwd: Option<String>,
        #[arg(long, value_parser = ["codex", "antigravity", "zcode", "deepseek", "hermes", "claude"])]
        agent: Option<String>,
        #[arg(long, help = "Search the initial prompt")]
        query: Option<String>,
        #[arg(long)]
        cursor: Option<String>,
        #[arg(long)]
        limit: Option<u32>,
    },
    #[command(about = "Show a session and its paginated turn summaries")]
    Session {
        id: String,
        #[arg(long)]
        cursor: Option<String>,
        #[arg(long)]
        limit: Option<u32>,
    },
    #[command(about = "Start a task from a JSON file")]
    Start { file: PathBuf },
    #[command(about = "Resume an existing task's native session from a JSON file")]
    Resume { file: PathBuf },
    #[command(
        about = "Hand off a finished task to a new session from a JSON file (read-only by default)"
    )]
    Handoff { file: PathBuf },
    #[command(about = "Show a task")]
    Status { id: String },
    #[command(about = "Wait up to 20 seconds for a task")]
    Wait { id: String },
    #[command(
        about = "Cancel a managed task. Verify Hermes gateway task completion in the original client"
    )]
    Cancel { id: String },
    #[command(about = "Stop the background service when idle")]
    Stop {
        #[arg(long, help = "Also cancel the active tasks confirmed at stop time")]
        cancel_active: bool,
    },
    #[command(about = "Check for client updates and print the results as JSON")]
    Update {
        #[arg(long, help = "Check for updates (the default)")]
        check: bool,
        #[arg(
            long,
            conflicts_with = "check",
            help = "Download, verify and replace the standalone CLI"
        )]
        apply: bool,
        #[arg(long, value_name = "URL", help = "Specify the release manifest URL")]
        manifest_url: Option<String>,
    },
    #[command(about = "Generate frontend types from the Rust contracts")]
    Bindings { output: PathBuf },
    #[command(about = "Verify the stdio MCP connection and optionally run a read-only test task")]
    McpCheck {
        #[arg(long)]
        cwd: Option<String>,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let data_dir = cli.data_dir.unwrap_or_else(default_data_dir);
    if matches!(cli.command, Action::Paths) {
        println!(
            "{}",
            serde_json::json!({
                "data_dir": std::path::absolute(data_dir)?,
                "cli_path": std::env::current_exe()?,
                "api_version": SERVICE_COMPAT_VERSION,
            })
        );
        return Ok(());
    }
    let command_name = match &cli.command {
        Action::Serve { .. } => "serve",
        Action::Paths => unreachable!(),
        Action::Mcp { .. } => "mcp",
        Action::Connect { .. } => "connect",
        Action::Doctor => "doctor",
        Action::Settings { .. } => "settings",
        Action::Tasks => "tasks",
        Action::Sessions { .. } => "sessions",
        Action::Session { .. } => "session",
        Action::Start { .. } => "start",
        Action::Resume { .. } => "resume",
        Action::Handoff { .. } => "handoff",
        Action::Status { .. } => "status",
        Action::Wait { .. } => "wait",
        Action::Cancel { .. } => "cancel",
        Action::Stop { .. } => "stop",
        Action::Update {
            manifest_url,
            apply,
            ..
        } => {
            let result = if *apply {
                apply_cli_update(env!("CARGO_PKG_VERSION"), manifest_url.as_deref()).await
            } else {
                check_for_updates(
                    env!("CARGO_PKG_VERSION"),
                    manifest_url.as_deref(),
                    UpdateTarget::Cli,
                )
                .await
            }
            .map_err(|error| anyhow::anyhow!(error.message))?;
            println!("{}", serde_json::to_string_pretty(&result)?);
            if *apply && result.update_available {
                eprintln!(
                    "CLI updated. After active tasks finish, restart pivor serve manually and reconnect your MCP client"
                );
            }
            return Ok(());
        }
        Action::Bindings { .. } => "bindings",
        Action::McpCheck { .. } => "mcp-check",
    };
    run(data_dir.clone(), cli.command).await.inspect_err(|_| {
        let _ = app_log::append(
            &data_dir,
            ServiceLogLevel::Error,
            "cli",
            "Command failed",
            Some(command_name),
        );
    })
}

async fn run(data_dir: PathBuf, action: Action) -> anyhow::Result<()> {
    match action {
        Action::Serve { desktop: true } => pivor_service::serve_desktop(data_dir).await?,
        Action::Serve { desktop: false } => serve(data_dir).await?,
        Action::Connect {
            scan,
            client,
            replace,
            check,
            confirm_config,
        } => {
            connect(&data_dir, scan, client, replace, check, confirm_config).await?;
        }
        Action::Bindings { output } => {
            if let Some(parent) = output.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(output, pivor_core::typescript_bindings())?;
        }
        Action::Mcp { client: source } => {
            let client = ServiceClient::discover(&data_dir).await?;
            let service =
                pivor_service::mcp::PivorMcp::new(pivor_service::mcp::Backend::Remote(client))
                    .with_client(
                        source
                            .map(|value| serde_json::from_value(serde_json::Value::String(value)))
                            .transpose()?,
                    )
                    .serve(rmcp::transport::stdio())
                    .await?;
            service.waiting().await?;
        }
        Action::McpCheck { cwd } => {
            use rmcp::model::CallToolRequestParams;
            let mut command = tokio::process::Command::new(std::env::current_exe()?);
            command.arg("--data-dir").arg(&data_dir).arg("mcp");
            command.env("PIVOR_MCP_DIAGNOSTIC", "1");
            command
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .kill_on_drop(true);
            let mut child = command.spawn()?;
            let service =
                ().serve((child.stdout.take().unwrap(), child.stdin.take().unwrap()))
                    .await?;
            let tools = service.list_tools(Default::default()).await?;
            anyhow::ensure!(
                tools_match_contract(&tools.tools),
                "The MCP tool list does not match the current contract"
            );
            println!("{}", serde_json::to_string_pretty(&tools)?);
            let agents = service
                .call_tool(CallToolRequestParams::new("cli_list"))
                .await?;
            println!("{}", serde_json::to_string_pretty(&agents)?);
            if let Some(cwd) = cwd {
                let started = service.call_tool(CallToolRequestParams::new("task_start").with_arguments(serde_json::json!({"cli_id":"codex","cwd":cwd,"prompt":"Reply with PIVOR_READY only. Do not call any tools.","timeout_secs":60,"idempotency_key":format!("mcp-check-{}", std::process::id())}).as_object().unwrap().clone())).await?;
                println!("{}", serde_json::to_string_pretty(&started)?);
                anyhow::ensure!(
                    started.is_error != Some(true),
                    "MCP failed to create the task"
                );
                if let Some(id) = started
                    .structured_content
                    .as_ref()
                    .and_then(|value| value["id"].as_str())
                {
                    loop {
                        let result = service
                            .call_tool(
                                CallToolRequestParams::new("task_wait").with_arguments(
                                    serde_json::json!({"task_id":id,"timeout_secs":20})
                                        .as_object()
                                        .unwrap()
                                        .clone(),
                                ),
                            )
                            .await?;
                        println!("{}", serde_json::to_string_pretty(&result)?);
                        let state = result
                            .structured_content
                            .as_ref()
                            .and_then(|value| value["state"].as_str())
                            .ok_or_else(|| anyhow::anyhow!("MCP did not return a task state"))?;
                        match state {
                            "queued" | "starting" | "running" | "cancelling" => continue,
                            "waiting_input" => {
                                eprintln!("Review the pending request in Pivor desktop");
                                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                            }
                            "succeeded" => break,
                            _ => anyhow::bail!("The MCP test task failed. See the result above"),
                        }
                    }
                } else {
                    anyhow::bail!("MCP did not return a task ID");
                }
            }
            service.cancel().await?;
            child.wait().await?;
        }
        Action::Stop { cancel_active } => {
            pivor_client::stop_running_service(&data_dir, cancel_active).await?;
            println!("{}", serde_json::json!({"stopped":true}));
        }
        action => {
            let client = ServiceClient::discover(&data_dir).await?;
            let value = match action {
                Action::Doctor => {
                    let connections = client.connections().await?;
                    serde_json::json!({ "health":client.health().await?, "agents":client.agents().await?, "connections":connections, "connection_history":client.connection_history().await? })
                }
                Action::Settings { file } => serde_json::to_value(if let Some(file) = file {
                    client
                        .save_settings(&serde_json::from_slice::<Settings>(&std::fs::read(file)?)?)
                        .await?
                } else {
                    client.settings().await?
                })?,
                Action::Tasks => serde_json::to_value(client.tasks().await?)?,
                Action::Sessions {
                    cwd,
                    agent,
                    query,
                    cursor,
                    limit,
                } => serde_json::to_value(
                    client
                        .sessions(&ListSessionsRequest {
                            cwd,
                            cli_id: agent
                                .map(|value| {
                                    serde_json::from_value(serde_json::Value::String(value))
                                })
                                .transpose()?,
                            query,
                            cursor,
                            limit,
                        })
                        .await?,
                )?,
                Action::Session { id, cursor, limit } => serde_json::to_value(
                    client
                        .session(&GetSessionRequest {
                            session_id: id,
                            cursor,
                            limit,
                        })
                        .await?,
                )?,
                Action::Start { file } => serde_json::to_value(
                    client
                        .start(&serde_json::from_slice::<StartTaskRequest>(
                            &std::fs::read(file)?,
                        )?)
                        .await?,
                )?,
                Action::Resume { file } => serde_json::to_value(
                    client
                        .resume(&serde_json::from_slice::<ResumeTaskRequest>(
                            &std::fs::read(file)?,
                        )?)
                        .await?,
                )?,
                Action::Handoff { file } => serde_json::to_value(
                    client
                        .handoff(&serde_json::from_slice::<HandoffTaskRequest>(
                            &std::fs::read(file)?,
                        )?)
                        .await?,
                )?,
                Action::Status { id } => serde_json::to_value(client.task(&id).await?)?,
                Action::Wait { id } => serde_json::to_value(
                    client
                        .wait(&WaitTaskRequest {
                            task_id: id,
                            timeout_secs: Some(20),
                        })
                        .await?,
                )?,
                Action::Cancel { id } => serde_json::to_value(client.cancel(&id).await?)?,
                _ => unreachable!(),
            };
            println!("{}", serde_json::to_string_pretty(&value)?);
        }
    }
    Ok(())
}

async fn serve(data_dir: PathBuf) -> anyhow::Result<()> {
    use std::io::{IsTerminal, Write};
    let start = match pivor_client::inspect_service_start(&data_dir).await? {
        Some(start) => start,
        None => match pivor_service::serve(data_dir.clone()).await {
            Err(error) if error.code == "already_running" => {
                pivor_client::wait_for_service_start(&data_dir, None).await?
            }
            result => return Ok(result?),
        },
    };
    let (status, reuse) = match start {
        ServiceStart::Reused(status) => (status, true),
        ServiceStart::VersionMismatch(status) => (status, false),
        ServiceStart::Started(_) => unreachable!(),
    };
    let origin = match status.health.origin {
        ServiceOrigin::Cli => "CLI",
        ServiceOrigin::Desktop => "desktop",
        ServiceOrigin::Unknown => "unknown origin",
    };
    eprintln!(
        "Pivor {} is already running ({origin}) in {}",
        status.health.version, status.health.data_dir
    );
    if reuse {
        eprintln!("Reusing the existing service. This terminal can be closed.");
        return Ok(());
    }
    let active: Vec<_> = status
        .recent_tasks
        .iter()
        .filter(|task| !task.state.is_terminal())
        .collect();
    eprintln!(
        "This CLI is Pivor {}. Switching will stop the running service and cancel {} active task(s).",
        env!("CARGO_PKG_VERSION"),
        active.len()
    );
    for task in &active {
        eprintln!("  {}  {}", task.cli_id.display_name(), task.id);
    }
    anyhow::ensure!(
        std::io::stdin().is_terminal() && std::io::stderr().is_terminal(),
        "The running service was left unchanged. Run pivor serve in a terminal to confirm the switch"
    );
    eprint!("Stop the running service and switch to this CLI? [y/N] ");
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        eprintln!("The running service was left unchanged.");
        return Ok(());
    }
    let request = StopServiceRequest {
        instance_id: status.health.instance_id,
        active_task_ids: active.into_iter().map(|task| task.id.clone()).collect(),
    };
    pivor_client::stop_for_switch(&data_dir, &request).await?;
    Ok(pivor_service::serve(data_dir).await?)
}

async fn connect(
    data_dir: &std::path::Path,
    scan: bool,
    selected: Option<String>,
    replace: bool,
    check: bool,
    confirm_config: Option<String>,
) -> anyhow::Result<()> {
    use std::io::{IsTerminal, Write};
    let client = ServiceClient::discover(data_dir).await?;
    let clients = client.connections().await?;
    if scan {
        anyhow::ensure!(
            selected.is_none() && !replace,
            "--scan cannot be used with --client or --replace"
        );
        println!("{}", serde_json::to_string_pretty(&clients)?);
        return Ok(());
    }
    let interactive = selected.is_none();
    let target = if let Some(selected) = selected {
        let id: CliId = serde_json::from_value(serde_json::Value::String(selected))?;
        clients
            .iter()
            .find(|item| item.id == id)
            .ok_or_else(|| anyhow::anyhow!("Client not found"))?
    } else {
        anyhow::ensure!(
            std::io::stdin().is_terminal(),
            "Use --scan or --client <client> in non-interactive mode"
        );
        for (index, item) in clients.iter().enumerate() {
            println!(
                "{}: {} | {}\n   {}",
                index + 1,
                item.id.executable(),
                item.detail,
                item.config_path
            );
            if let Some(command) = &item.other_mcp_command {
                println!("   Configured executable: {command}");
            }
            if let Some(command) = &item.mcp_command {
                println!("   Current executable: {command}");
            }
            for check in &item.items {
                let state = match check.state {
                    McpCheckItemState::Ready => "Ready",
                    McpCheckItemState::Outdated => "Update available",
                    McpCheckItemState::Conflict => "Conflict",
                    McpCheckItemState::Missing => "Missing",
                    McpCheckItemState::Invalid => "Invalid",
                };
                println!("   {} | {}: {}", check.label, state, check.detail);
                if let Some(path) = &check.path {
                    for line in path.lines() {
                        println!("     {line}");
                    }
                }
            }
        }
        print!("Enter a client number to install (press Enter to cancel):");
        std::io::stdout().flush()?;
        let mut input = String::new();
        std::io::stdin().read_line(&mut input)?;
        if input.trim().is_empty() {
            return Ok(());
        }
        let index: usize = input
            .trim()
            .parse()
            .map_err(|_| anyhow::anyhow!("Enter a number from the list"))?;
        clients
            .get(index.wrapping_sub(1))
            .ok_or_else(|| anyhow::anyhow!("The number is not in the list"))?
    };
    if let Some(command) = &target.other_mcp_command {
        anyhow::ensure!(
            replace,
            "The MCP executable path differs. Configured: {command}. Current: {}. Review both paths before using --replace",
            target.mcp_command.as_deref().unwrap_or("unknown")
        );
    }
    if check {
        let result = client
            .check_mcp(&DiagnoseMcpRequest {
                target_cli_id: target.id,
                expected_revision: target.revision.clone(),
            })
            .await?;
        println!("{}", serde_json::to_string_pretty(&result)?);
        anyhow::ensure!(
            result
                .diagnostics
                .protocol
                .is_some_and(|check| check.passed),
            "MCP protocol check failed"
        );
        return Ok(());
    }
    let locations = target.locations.as_ref().ok_or_else(|| anyhow::anyhow!(
        "The service did not provide directory information. Upgrade or restart the service after running tasks finish, then rescan"
    ))?;
    anyhow::ensure!(
        target.state != "invalid" && !target.config_path.is_empty(),
        "{}",
        target.detail
    );
    let confirm_target = if let Some(path) = confirm_config {
        anyhow::ensure!(
            std::path::Path::new(&path).is_absolute() && path == target.config_path,
            "--confirm-config must match the exact absolute config_path from pivor connect --scan"
        );
        true
    } else if let Some(reason) = locations.review_reason {
        anyhow::ensure!(
            interactive,
            "Run pivor connect --scan and review the target files. Retry with --client and --confirm-config <absolute config_path>. Use --replace separately for conflicts"
        );
        eprintln!(
            "{}",
            match reason {
                TargetReviewReason::DifferentRoots =>
                    "Tasks and MCP use different configuration directories.",
                TargetReviewReason::CustomUnverified =>
                    "The client's active directory could not be verified. Review the installation location.",
            }
        );
        eprintln!(
            "Execution directory ({}): {}",
            source_name(locations.execution_source),
            locations.execution_root.as_deref().unwrap_or("unverified")
        );
        eprintln!(
            "MCP configuration ({}): {}",
            source_name(locations.target_source),
            target.config_path
        );
        for item in &target.items {
            if item.id != "mcp_config"
                && let Some(path) = &item.path
            {
                eprintln!("{}: {path}", item.label);
            }
        }
        eprint!("Install at this location? [y/N] ");
        std::io::stderr().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            return Ok(());
        }
        true
    } else {
        false
    };
    let result = client
        .install_mcp(&InstallMcpRequest {
            target_cli_id: target.id,
            expected_revision: target.revision.clone(),
            replace,
            confirm_target,
        })
        .await?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    eprintln!(
        "Configuration verified. Reload MCP in the client or start a new session. The client connection has yet to be verified."
    );
    Ok(())
}

fn source_name(source: LocationSource) -> &'static str {
    match source {
        LocationSource::Default => "default",
        LocationSource::ServiceEnv => "service environment",
        LocationSource::LoginShell => "login shell",
        LocationSource::Native => "managed by CLI",
        LocationSource::Invalid => "invalid",
        LocationSource::Isolated => "isolated",
    }
}
