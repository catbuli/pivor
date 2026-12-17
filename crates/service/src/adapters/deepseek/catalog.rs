use super::{
    RuntimeProfile, configuration_diagnostics,
    model::{parse_config_options, unsupported_model},
    runtime_config,
};
use crate::{
    adapters::interaction,
    executables::ExecutableEnvironment,
    files::RuntimeFileKind,
    process::{
        ManagedChild, collect_output_until,
        model_query::{MAX_QUERY_BYTES, ModelRpc, consume_stderr, query_error, query_timeout},
    },
};
use pivor_core::{ApiError, CliId, CliModelCatalog};
use serde_json::{Value, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{process::Command, time::Instant};
use tokio_util::sync::CancellationToken;

const EXIT_GRACE: Duration = Duration::from_secs(1);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

pub(in crate::adapters) async fn query_models(
    executable: &Path,
    environment: &ExecutableEnvironment,
    model: Option<&str>,
    timeout: Duration,
) -> Result<CliModelCatalog, ApiError> {
    let mut temporary = tempfile::Builder::new();
    temporary.prefix("pivor-dsh-models-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temporary.permissions(fs::Permissions::from_mode(0o700));
    }
    let directory = temporary
        .tempdir()
        .map_err(|_| query_error("Could not create Harness query isolation"))?;
    let cwd = directory.path();
    let native_home = native_home(environment)?;
    let web_home = cwd.join("web-home");
    let acp_home = cwd.join("acp-home");
    let web = discovery_command(environment, executable, cwd, &web_home);
    let acp_export = discovery_command(environment, executable, cwd, &acp_home);
    let mut acp = discovery_command(environment, executable, cwd, &acp_home);
    let model = model.map(str::to_owned);
    let deadline = Instant::now() + timeout;
    let cancel = CancellationToken::new();
    let _guard = cancel.clone().drop_guard();
    tokio::spawn(async move {
        let result = async {
            prepare_homes(&native_home, &web_home, &acp_home).map_err(|_| {
                query_error("Could not safely isolate Harness profile or credential files")
            })?;
            let web = export_profile(web, "web", deadline, &cancel).await?;
            let target = export_profile(acp_export, "acp", deadline, &cancel).await?;
            let cwd = directory.path();
            let (contents, _) = runtime_config(
                &web,
                &target,
                RuntimeProfile::AcpDiscovery { isolation_dir: cwd },
                None,
                None,
            )?;
            let patch = RuntimeFileKind::ConfigurationPatch
                .write(cwd, &contents)
                .map_err(|_| query_error("Could not write the Harness ACP discovery patch"))?;
            acp.args(["--profile", "acp", "--patch"]).arg(&patch);
            let cwd = cwd
                .to_str()
                .ok_or_else(|| query_error("The Harness ACP isolation path must be valid UTF-8"))?;
            query_acp(acp, cwd, model.as_deref(), deadline, &cancel).await
        }
        .await;
        directory
            .close()
            .map_err(|_| query_error("Could not remove the Harness query isolation directory"))?;
        result
    })
    .await
    .map_err(|_| query_error("Harness model discovery did not complete"))?
}

fn discovery_command(
    environment: &ExecutableEnvironment,
    executable: &Path,
    cwd: &Path,
    home: &Path,
) -> Command {
    let mut command = environment.command(CliId::Deepseek, executable, cwd);
    command
        .env("DSH_HOME", home)
        .env("DSH_AGENTS_HOME", cwd.join("agents-home"))
        .env("DSH_TELEMETRY_DISABLED", "1");
    command
}

fn native_home(environment: &ExecutableEnvironment) -> Result<PathBuf, ApiError> {
    let home = environment.home.as_deref();
    let root = environment
        .directories(CliId::Deepseek)
        .execution
        .filter(|path| !path.as_os_str().to_string_lossy().trim().is_empty())
        .or_else(|| home.map(|home| home.join(".dsh")))
        .ok_or_else(|| query_error("Could not locate the Harness home"))?;
    let root = if let Ok(suffix) = root.strip_prefix("~") {
        home.ok_or_else(|| query_error("Could not expand the Harness home"))?
            .join(suffix)
    } else {
        root
    };
    if !root.is_absolute() {
        return Err(query_error(
            "The Harness model query requires an absolute Harness home",
        ));
    }
    Ok(root)
}

fn prepare_homes(native: &Path, web: &Path, acp: &Path) -> io::Result<()> {
    let native_web = native.join("profiles/web");
    let web_profile = web.join("profiles/web");
    fs::create_dir_all(&web_profile)?;
    fs::create_dir(acp)?;
    copy_profile_file(native, web, "cordis.patch.yml")?;
    for name in ["cordis.patch.yml", "package.json", "compatibility.json"] {
        copy_profile_file(&native_web, &web_profile, name)?;
    }
    link_input(&native_web, &web_profile, "node_modules", true)?;
    link_input(native, acp, ".credentials.yaml", false)?;
    link_input(native, acp, ".env", false)
}

fn copy_profile_file(source: &Path, target: &Path, name: &str) -> io::Result<()> {
    let input = source.join(name);
    let metadata = match input.metadata() {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound && !input.is_symlink() => {
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    if !metadata.is_file() || metadata.len() > MAX_QUERY_BYTES {
        return Err(io::Error::other("Invalid Harness profile file"));
    }
    fs::copy(input, target.join(name))?;
    Ok(())
}

fn link_input(source: &Path, target: &Path, name: &str, directory: bool) -> io::Result<()> {
    let source = source.join(name);
    let source = match source.canonicalize() {
        Ok(path) => path,
        Err(error) if error.kind() == io::ErrorKind::NotFound && !source.is_symlink() => {
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    let metadata = source.metadata()?;
    if !(if directory {
        metadata.is_dir()
    } else {
        metadata.is_file()
    }) {
        return Err(io::Error::other("Invalid Harness input path"));
    }
    let target = target.join(name);
    #[cfg(unix)]
    return std::os::unix::fs::symlink(source, target);
    #[cfg(windows)]
    return if directory {
        std::os::windows::fs::symlink_dir(source, target)
    } else {
        std::os::windows::fs::symlink_file(source, target)
    };
    #[cfg(not(any(unix, windows)))]
    Err(io::Error::other("Harness input links are unavailable"))
}

async fn interruption(deadline: Instant, cancel: &CancellationToken) -> io::Error {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => io::ErrorKind::Interrupted.into(),
        _ = tokio::time::sleep_until(deadline) => io::ErrorKind::TimedOut.into(),
    }
}

fn interrupted_query(error: io::Error, context: impl FnOnce() -> String) -> ApiError {
    match error.kind() {
        io::ErrorKind::TimedOut => query_timeout(),
        io::ErrorKind::Interrupted => ApiError::new(
            "model_query_cancelled",
            "The Harness model query was cancelled",
        ),
        _ => query_error(context()),
    }
}

fn check_active(deadline: Instant, cancel: &CancellationToken) -> Result<(), ApiError> {
    if cancel.is_cancelled() {
        return Err(interrupted_query(
            io::ErrorKind::Interrupted.into(),
            String::new,
        ));
    }
    if Instant::now() >= deadline {
        return Err(query_timeout());
    }
    Ok(())
}

async fn export_profile(
    mut command: Command,
    profile: &str,
    deadline: Instant,
    cancel: &CancellationToken,
) -> Result<Vec<u8>, ApiError> {
    check_active(deadline, cancel)?;
    command.args(["--profile", profile, "--dump-config"]);
    let failure = || format!("Could not export Harness {profile} configuration");
    let child = ManagedChild::spawn(command).map_err(|_| query_error(failure()))?;
    let output = collect_output_until(child, MAX_QUERY_BYTES, interruption(deadline, cancel))
        .await
        .map_err(|error| interrupted_query(error, failure))?;
    if !output.status.success()
        || configuration_diagnostics(&String::from_utf8_lossy(&output.stderr))
            .next()
            .is_some()
    {
        return Err(query_error(failure()));
    }
    Ok(output.stdout)
}

async fn query_acp(
    command: Command,
    cwd: &str,
    model: Option<&str>,
    deadline: Instant,
    cancel: &CancellationToken,
) -> Result<CliModelCatalog, ApiError> {
    check_active(deadline, cancel)?;
    let mut process = ManagedChild::spawn_with_stdin(command, Stdio::piped())
        .map_err(|_| query_error("Could not start Harness ACP"))?;
    let mut exited = false;
    let query = async {
        let mut rpc = ModelRpc::from_child(&mut process)?;
        let stderr = process
            .child
            .stderr
            .take()
            .ok_or_else(|| query_error("Could not read Harness ACP diagnostics"))?;
        let exchange = async {
            let catalog = discover(&mut rpc, cwd, model).await;
            drop(rpc);
            match tokio::time::timeout(EXIT_GRACE, process.wait_for_exit()).await {
                Ok(Ok(())) => exited = true,
                Ok(Err(_)) if catalog.is_ok() => {
                    return Err(query_error("Could not wait for Harness ACP to exit"));
                }
                _ => {}
            }
            catalog
        };
        tokio::pin!(exchange);
        let diagnostics = consume_stderr(stderr);
        tokio::pin!(diagnostics);
        tokio::select! {
            biased;
            diagnostics = &mut diagnostics => match diagnostics {
                Ok(()) => exchange.await,
                Err(_) => Err(query_error("Could not read Harness ACP diagnostics within the output limit")),
            },
            result = &mut exchange => result,
        }
    };
    let result = tokio::select! {
        biased;
        error = interruption(deadline, cancel) => {
            Err(interrupted_query(error, String::new))
        }
        result = query => result,
    };
    let status = process
        .terminate_process_tree()
        .await
        .map_err(|_| query_error("Could not clean up Harness ACP"))?;
    let catalog = result?;
    if exited && !status.success() {
        return Err(query_error("Harness ACP exited unsuccessfully"));
    }
    Ok(catalog)
}

async fn acp_request(rpc: &mut ModelRpc, method: &str, params: Value) -> Result<Value, ApiError> {
    let id = rpc.next_id();
    rpc.send(interaction::acp_request(id, method, params))
        .await
        .map_err(|_| query_error("Could not send the Harness ACP request"))?;
    while let Some(value) = rpc
        .next_message()
        .await
        .map_err(|_| query_error("Could not read the Harness ACP response"))?
    {
        if let Some(method) = value["method"].as_str() {
            if method == "session/request_permission"
                && value["jsonrpc"] == "2.0"
                && let Some(request_id) = value
                    .get("id")
                    .filter(|id| id.is_number() || id.is_string())
            {
                let _ = rpc.send(interaction::acp_cancelled(request_id)).await;
                return Err(ApiError::new(
                    "model_query_cancelled",
                    "Harness requested unexpected permission during model discovery",
                ));
            }
            continue;
        }
        if value["id"] != id {
            continue;
        }
        if value["jsonrpc"] == "2.0" {
            match (value.get("result"), value.get("error")) {
                (Some(result), None) => return Ok(result.clone()),
                (None, Some(error))
                    if error["code"].as_i64().is_some() && error["message"].is_string() =>
                {
                    return Err(query_error(format!("Harness ACP rejected {method}")));
                }
                _ => {}
            }
        }
        return Err(query_error(format!(
            "Harness returned an invalid ACP response to {method}"
        )));
    }
    Err(query_error(
        "The Harness ACP connection closed or its output exceeded the 2 MiB limit",
    ))
}

async fn discover(
    rpc: &mut ModelRpc,
    cwd: &str,
    model: Option<&str>,
) -> Result<CliModelCatalog, ApiError> {
    let initialized = acp_request(
        rpc,
        "initialize",
        json!({
            "protocolVersion": 1,
            "clientCapabilities": {},
            "clientInfo": {"name": "pivor"}
        }),
    )
    .await?;
    if initialized["protocolVersion"] != 1 {
        return Err(query_error(
            "Harness returned an unsupported ACP protocol version",
        ));
    }
    let session = acp_request(rpc, "session/new", json!({"cwd": cwd, "mcpServers": []})).await?;
    let session_id = session["sessionId"]
        .as_str()
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| query_error("Harness did not return an ACP session ID"))?;
    let catalog = load_catalog(rpc, &session, session_id, model).await;
    if catalog
        .as_ref()
        .err()
        .is_some_and(|error| error.code == "model_query_cancelled")
    {
        return catalog;
    }
    let closed = tokio::time::timeout(
        CLOSE_TIMEOUT,
        acp_request(rpc, "session/close", json!({"sessionId": session_id})),
    )
    .await
    .unwrap_or_else(|_| Err(query_error("Harness ACP session close timed out")));
    match closed {
        Err(error) if error.code == "model_query_cancelled" => Err(error),
        closed => {
            let catalog = catalog?;
            closed?;
            Ok(catalog)
        }
    }
}

async fn load_catalog(
    rpc: &mut ModelRpc,
    session: &Value,
    session_id: &str,
    model: Option<&str>,
) -> Result<CliModelCatalog, ApiError> {
    let parsed = parse_config_options(session)?;
    let mut catalog = parsed.catalog;
    if let Some(model) = model.filter(|model| Some(*model) != catalog.default_model.as_deref()) {
        let selector = parsed.selectors.get(model).ok_or_else(unsupported_model)?;
        let response = acp_request(
            rpc,
            "session/set_config_option",
            json!({"sessionId": session_id, "configId": "model", "value": selector}),
        )
        .await?;
        let updated = parse_config_options(&response)?.catalog;
        if updated.default_model.as_deref() != Some(model) {
            return Err(query_error(
                "Harness did not select the requested model route",
            ));
        }
        let selected = updated
            .models
            .into_iter()
            .find(|entry| entry.id == model)
            .ok_or_else(unsupported_model)?;
        let destination = catalog
            .models
            .iter_mut()
            .find(|entry| entry.id == model)
            .ok_or_else(unsupported_model)?;
        for effort in &selected.reasoning_efforts {
            if !catalog.reasoning_efforts.contains(effort) {
                catalog.reasoning_efforts.push(effort.clone());
            }
        }
        destination.reasoning_efforts = selected.reasoning_efforts;
        destination.default_reasoning_effort = selected.default_reasoning_effort;
        destination.reasoning_efforts_known = Some(true);
    }
    Ok(catalog)
}
