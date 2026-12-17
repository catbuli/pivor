use pivor_core::*;
use serde::{Serialize, de::DeserializeOwned};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::Mutex;

pub mod app_log;
mod event_stream;
pub mod updates;

pub async fn wait_for_service_stop(data_dir: &Path, instance_id: &str) -> Result<(), ApiError> {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let bytes = match tokio::fs::read(data_dir.join("runtime.json")).await {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(error) => return Err(ApiError::new("shutdown_status_failed", format!("Could not verify service shutdown: {error}"))),
            };
            let current: Discovery = serde_json::from_slice(&bytes).map_err(|_| {
                ApiError::new("invalid_discovery", "Could not verify service shutdown because its discovery information is invalid")
            })?;
            if current.instance_id != instance_id {
                return Err(ApiError::new("instance_mismatch", "Another service started while stopping. Retry after reviewing its active tasks"));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }).await.map_err(|_| ApiError::new("shutdown_timeout", "The service is still cleaning up tasks. Wait before retrying"))?
}

pub fn default_data_dir() -> PathBuf {
    if let Some(path) = std::env::var_os("PIVOR_DATA_DIR") {
        return PathBuf::from(path);
    }
    directories::ProjectDirs::from("dev", "pivor", "Pivor")
        .map(|dirs| dirs.data_local_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".pivor"))
}

pub fn desktop_session(data_dir: &Path) -> std::io::Result<std::fs::File> {
    app_log::ensure_file(data_dir)?;
    let file = app_log::private_file(&data_dir.join("desktop.lock"))?;
    fs2::FileExt::lock_shared(&file)?;
    Ok(file)
}

pub fn desktop_running(data_dir: &Path) -> std::io::Result<bool> {
    let file = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(data_dir.join("desktop.lock"))
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    match fs2::FileExt::try_lock_exclusive(&file) {
        Ok(()) => Ok(false),
        Err(error) if error.raw_os_error() == fs2::lock_contended_error().raw_os_error() => {
            Ok(true)
        }
        Err(error) => Err(error),
    }
}

pub async fn start_desktop_service(
    data_dir: &Path,
    executable: &Path,
) -> Result<ServiceStart, ApiError> {
    if !matches!(desktop_running(data_dir), Ok(true)) {
        return Err(ApiError::new(
            "startup_failed",
            "A desktop session is required to start the desktop service",
        ));
    }
    if let Some(existing) = inspect_service_start(data_dir).await? {
        return Ok(existing);
    }
    let _ = app_log::append(
        data_dir,
        ServiceLogLevel::Info,
        "client/runtime",
        "Starting the background service",
        None,
    );
    let child = spawn_service(data_dir, executable).inspect_err(|_| {
        let _ = app_log::append(
            data_dir,
            ServiceLogLevel::Error,
            "client/runtime",
            "The background service failed to start",
            Some("startup_failed"),
        );
    })?;
    let child_pid = child.id();
    reap_detached_service_process(child);
    let result = wait_for_service_start(data_dir, Some(child_pid)).await;
    let (level, message) = if result.is_ok() {
        (ServiceLogLevel::Info, "Background service ready")
    } else {
        (ServiceLogLevel::Error, "Background service startup failed")
    };
    let _ = app_log::append(
        data_dir,
        level,
        "client/runtime",
        message,
        result.as_ref().err().map(|error| error.code.as_str()),
    );
    result
}

pub async fn wait_for_service_start(
    data_dir: &Path,
    child_pid: Option<u32>,
) -> Result<ServiceStart, ApiError> {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            tokio::time::sleep(Duration::from_millis(50)).await;
            match inspect_service_start(data_dir).await {
                Ok(Some(ServiceStart::Reused(status))) if child_pid.is_some() => {
                    let discovery = ServiceClient::read_discovery(data_dir).await?;
                    if discovery.instance_id != status.health.instance_id {
                        continue;
                    }
                    return Ok(if Some(discovery.pid) == child_pid {
                        ServiceStart::Started(status)
                    } else {
                        ServiceStart::Reused(status)
                    });
                }
                Ok(Some(other)) => return Ok(other),
                Ok(None) => continue,
                Err(error) => return Err(error),
            }
        }
    })
    .await.map_err(|_| ApiError::new(
        "startup_failed",
        "Timed out starting the background service. Check pivor.log or service.stderr.log in the data directory",
    ))?
}

const PREVIOUS_SERVICE_COMPAT_VERSION: u32 = 4;
const ACTIVE_TASKS_QUERY: routes::TaskListQuery = routes::TaskListQuery {
    active: Some(true),
    kind: None,
};

pub async fn inspect_service_start(data_dir: &Path) -> Result<Option<ServiceStart>, ApiError> {
    let found = match ServiceClient::read_local_discovery(data_dir).await {
        Ok(discovery) => discovery,
        Err(error) if error.code == "service_unavailable" => return Ok(None),
        Err(error) => return Err(error),
    };
    if !matches!(
        found.api_version,
        SERVICE_COMPAT_VERSION | PREVIOUS_SERVICE_COMPAT_VERSION
    ) {
        return Err(incompatible_service());
    }
    let client = ServiceClient::new(data_dir, found.clone())?;
    let health = match client.verify_discovery(&found).await {
        Ok(health) => health,
        Err(error) if error.code == "service_unavailable" => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut status: ServiceStatus = client
        .send(
            client.authenticated_request(&found, reqwest::Method::GET, routes::SERVICE)?,
            None,
        )
        .await?;
    if status.health.instance_id != found.instance_id
        || status.health.version != health.version
        || status.health.api_version != health.api_version
    {
        return Err(instance_changed());
    }
    Ok(Some(if same_version(&status.health) {
        ServiceStart::Reused(status)
    } else {
        let active = client.active_task_summaries(&found).await?;
        status.recent_tasks.retain(|task| task.state.is_terminal());
        status.recent_tasks.splice(..0, active);
        ServiceStart::VersionMismatch(status)
    }))
}

fn same_version(health: &Health) -> bool {
    health.api_version == SERVICE_COMPAT_VERSION && health.version == env!("CARGO_PKG_VERSION")
}

fn instance_changed() -> ApiError {
    ApiError::new(
        "instance_mismatch",
        "The service changed. Review and confirm again",
    )
}

pub async fn stop_for_switch(
    data_dir: &Path,
    request: &StopServiceRequest,
) -> Result<(), ApiError> {
    let discovery = ServiceClient::read_local_discovery(data_dir).await?;
    if discovery.instance_id != request.instance_id {
        return Err(instance_changed());
    }
    if !matches!(
        discovery.api_version,
        SERVICE_COMPAT_VERSION | PREVIOUS_SERVICE_COMPAT_VERSION
    ) {
        return Err(incompatible_service());
    }
    let client = ServiceClient::new(data_dir, discovery.clone())?;
    let health = client.verify_discovery(&discovery).await?;
    if health.instance_id != request.instance_id || same_version(&health) {
        return Err(instance_changed());
    }
    stop_discovered_service(&client, &discovery, request).await
}

async fn stop_for_upgrade(data_dir: &Path) -> Result<(), ApiError> {
    let discovery = ServiceClient::read_local_discovery(data_dir).await?;
    if discovery.api_version != PREVIOUS_SERVICE_COMPAT_VERSION {
        return Err(incompatible_service());
    }
    let client = ServiceClient::new(data_dir, discovery.clone())?;
    let health = client.verify_discovery(&discovery).await?;
    if health.active_tasks != 0 {
        return Err(ApiError::new(
            "active_tasks_running",
            "The previous service still has active tasks. Let them finish, then retry",
        ));
    }
    let request = StopServiceRequest {
        instance_id: health.instance_id,
        active_task_ids: Vec::new(),
    };
    stop_discovered_service(&client, &discovery, &request).await
}

async fn stop_discovered_service(
    client: &ServiceClient,
    discovery: &Discovery,
    request: &StopServiceRequest,
) -> Result<(), ApiError> {
    client
        .send::<serde_json::Value>(
            client
                .authenticated_request(discovery, reqwest::Method::POST, routes::SERVICE_STOP)?
                .json(request),
            None,
        )
        .await?;
    wait_for_service_stop(&client.data_dir, &request.instance_id).await
}

async fn desktop_update_service(
    data_dir: &Path,
) -> Result<Option<(ServiceClient, Discovery)>, ApiError> {
    let discovery = match ServiceClient::read_discovery(data_dir).await {
        Ok(discovery) => discovery,
        Err(error)
            if matches!(
                error.code.as_str(),
                "service_unavailable" | "incompatible_service"
            ) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let client = ServiceClient::new(data_dir, discovery.clone())?;
    let health = match client.verify_discovery(&discovery).await {
        Ok(health) => health,
        Err(error) if error.code == "service_unavailable" => return Ok(None),
        Err(error) => return Err(error),
    };
    Ok(
        (health.origin == ServiceOrigin::Desktop && same_version(&health))
            .then_some((client, discovery)),
    )
}

pub async fn desktop_update_stop_snapshot(
    data_dir: &Path,
) -> Result<Option<ServiceStopSnapshot>, ApiError> {
    let Some((client, discovery)) = desktop_update_service(data_dir).await? else {
        return Ok(None);
    };
    let active_tasks = client.active_task_summaries(&discovery).await?;
    Ok(Some(ServiceStopSnapshot {
        instance_id: discovery.instance_id,
        active_tasks,
    }))
}

pub async fn stop_desktop_service_for_update(
    data_dir: &Path,
    request: Option<&StopServiceRequest>,
) -> Result<(), ApiError> {
    match (desktop_update_service(data_dir).await?, request) {
        (None, None) => Ok(()),
        (Some((client, discovery)), Some(request))
            if discovery.instance_id == request.instance_id =>
        {
            stop_discovered_service(&client, &discovery, request).await
        }
        _ => Err(instance_changed()),
    }
}

pub async fn stop_running_service(data_dir: &Path, cancel_active: bool) -> Result<(), ApiError> {
    let (client, health) = match ServiceClient::discover_with_health(data_dir).await {
        Ok(pair) => pair,
        Err(e) if e.code == "incompatible_service" => {
            return stop_for_upgrade(data_dir).await;
        }
        Err(e) => return Err(e),
    };
    let instance_id = client.stop_verified(health, cancel_active).await?;
    wait_for_service_stop(data_dir, &instance_id).await
}

fn version_mismatch() -> ApiError {
    ApiError::new(
        "service_version_mismatch",
        "The service version differs. Review the running service in Settings before switching",
    )
}

fn incompatible_service() -> ApiError {
    ApiError::new(
        "incompatible_service",
        "Incompatible local service address or version. After tasks finish, stop it using a matching Pivor CLI and start the current version",
    )
}

fn service_unavailable() -> ApiError {
    ApiError::new(
        "service_unavailable",
        "Could not connect to the Pivor service. Open Pivor desktop or run `pivor serve` for this data directory, then reconnect",
    )
}

fn api_url(endpoint: &str, route: &str) -> Result<reqwest::Url, ApiError> {
    let base = reqwest::Url::parse(endpoint)
        .map_err(|_| ApiError::new("invalid_discovery", "Invalid service address"))?;
    base.join(&[routes::API_PREFIX, route].concat())
        .map_err(|_| service_unavailable())
}

fn spawn_service(data_dir: &Path, executable: &Path) -> Result<std::process::Child, ApiError> {
    std::fs::create_dir_all(data_dir)
        .map_err(|error| ApiError::new("startup_failed", error.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(data_dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|error| ApiError::new("startup_failed", error.to_string()))?;
    }
    let mut log_options = std::fs::OpenOptions::new();
    log_options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        log_options.mode(0o600);
    }
    let log = log_options
        .open(data_dir.join("service.stderr.log"))
        .map_err(|error| ApiError::new("startup_failed", error.to_string()))?;
    let mut command = std::process::Command::new(executable);
    command
        .env_remove("PIVOR_PARENT_TASK_ID")
        .env_remove("PIVOR_MCP_DIAGNOSTIC")
        .arg("--data-dir")
        .arg(data_dir)
        .arg("serve")
        .arg("--desktop")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(if cfg!(debug_assertions) {
            std::process::Stdio::inherit()
        } else {
            std::process::Stdio::from(log)
        });
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000008);
    }
    command.spawn().map_err(|error| {
        ApiError::new(
            "startup_failed",
            format!("Could not start the background service: {error}"),
        )
    })
}

fn reap_detached_service_process(mut child: std::process::Child) {
    std::thread::spawn(move || {
        let _ = child.wait();
    });
}

#[derive(Clone)]
pub struct ServiceClient {
    http: reqwest::Client,
    data_dir: PathBuf,
    discovery: Arc<Mutex<Discovery>>,
    require_same_version: bool,
}

impl ServiceClient {
    pub async fn for_desktop(data_dir: &Path) -> Result<Self, ApiError> {
        let (mut client, health) = Self::discover_with_health(data_dir).await?;
        if !same_version(&health) {
            return Err(version_mismatch());
        }
        client.require_same_version = true;
        Ok(client)
    }

    pub async fn discover(data_dir: &Path) -> Result<Self, ApiError> {
        Self::discover_with_health(data_dir)
            .await
            .map(|(client, _)| client)
    }

    pub async fn discover_with_health(data_dir: &Path) -> Result<(Self, Health), ApiError> {
        let discovery = Self::read_discovery(data_dir).await?;
        let client = Self::new(data_dir, discovery.clone())?;
        let health = client.verify_discovery(&discovery).await?;
        Ok((client, health))
    }

    fn new(data_dir: &Path, discovery: Discovery) -> Result<Self, ApiError> {
        Ok(Self {
            http: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(40))
                .build()
                .map_err(|e| ApiError::new("client_error", e.to_string()))?,
            data_dir: data_dir.to_path_buf(),
            discovery: Arc::new(Mutex::new(discovery)),
            require_same_version: false,
        })
    }

    async fn read_discovery(data_dir: &Path) -> Result<Discovery, ApiError> {
        let discovery = Self::read_local_discovery(data_dir).await?;
        if discovery.api_version != SERVICE_COMPAT_VERSION {
            return Err(incompatible_service());
        }
        Ok(discovery)
    }

    async fn read_local_discovery(data_dir: &Path) -> Result<Discovery, ApiError> {
        let bytes = tokio::fs::read(data_dir.join("runtime.json"))
            .await
            .map_err(|_| {
                ApiError::new(
                    "service_unavailable",
                    "Pivor is offline. Open Pivor desktop or run `pivor serve` for this data directory, then reconnect",
                )
            })?;
        let discovery: Discovery = serde_json::from_slice(&bytes).map_err(|_| {
            ApiError::new(
                "invalid_discovery",
                "Invalid service discovery information. Restart the service",
            )
        })?;
        let url = reqwest::Url::parse(&discovery.endpoint)
            .map_err(|_| ApiError::new("invalid_discovery", "Invalid service address"))?;
        let host_is_local = matches!(url.host_str(), Some("127.0.0.1" | "[::1]"));
        if url.scheme() != "http"
            || !host_is_local
            || discovery.endpoint != url.origin().ascii_serialization()
            || discovery.token.is_empty()
            || discovery.instance_id.is_empty()
        {
            return Err(incompatible_service());
        }
        Ok(discovery)
    }

    async fn verify_discovery(&self, discovery: &Discovery) -> Result<Health, ApiError> {
        let health: Health = self
            .send(
                self.authenticated_request(discovery, reqwest::Method::GET, routes::HEALTH)?,
                None,
            )
            .await?;
        if health.instance_id != discovery.instance_id
            || health.api_version != discovery.api_version
        {
            return Err(ApiError::new(
                "instance_mismatch",
                "The service instance has changed. Reconnect to the service",
            ));
        }
        let expected = tokio::fs::canonicalize(&self.data_dir).await;
        let actual = tokio::fs::canonicalize(&health.data_dir).await;
        if !matches!((expected, actual), (Ok(expected), Ok(actual)) if expected == actual) {
            return Err(ApiError::new(
                "instance_mismatch",
                "The running service uses another data directory",
            ));
        }
        Ok(health)
    }

    async fn current_discovery(&self) -> Result<Discovery, ApiError> {
        let mut current = self.discovery.lock().await;
        let discovery = Self::read_discovery(&self.data_dir).await?;
        if discovery.endpoint != current.endpoint
            || discovery.token != current.token
            || discovery.instance_id != current.instance_id
        {
            let health = self.verify_discovery(&discovery).await?;
            if self.require_same_version && !same_version(&health) {
                return Err(version_mismatch());
            }
            *current = discovery;
        }
        Ok(current.clone())
    }

    fn authenticated_request(
        &self,
        discovery: &Discovery,
        method: reqwest::Method,
        route: &str,
    ) -> Result<reqwest::RequestBuilder, ApiError> {
        Ok(self
            .http
            .request(method, api_url(&discovery.endpoint, route)?)
            .bearer_auth(&discovery.token))
    }

    async fn current_request(
        &self,
        method: reqwest::Method,
        route: &str,
    ) -> Result<reqwest::RequestBuilder, ApiError> {
        let discovery = self.current_discovery().await?;
        self.authenticated_request(&discovery, method, route)
    }

    pub async fn request<T: DeserializeOwned, B: Serialize + ?Sized>(
        &self,
        method: reqwest::Method,
        route: &str,
        body: Option<&B>,
    ) -> Result<T, ApiError> {
        let mut request = self.current_request(method, route).await?;
        if let Some(body) = body {
            request = request.json(body);
        }
        self.send(request, None).await
    }

    async fn send<T: DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
        missing_route_error: Option<ApiError>,
    ) -> Result<T, ApiError> {
        let response = request.send().await.map_err(|_| service_unavailable())?;
        if !response.status().is_success() {
            let not_found = response.status() == reqwest::StatusCode::NOT_FOUND;
            return Err(response.json::<ApiError>().await.unwrap_or_else(|_| {
                if not_found && let Some(error) = missing_route_error {
                    return error;
                }
                ApiError::new(
                    "service_error",
                    "The service returned an invalid error response",
                )
            }));
        }
        response
            .json()
            .await
            .map_err(|_| ApiError::new("invalid_response", "Invalid service response format"))
    }

    pub async fn health(&self) -> Result<Health, ApiError> {
        self.get(routes::HEALTH).await
    }
    pub async fn service_status(&self) -> Result<ServiceStatus, ApiError> {
        self.get(routes::SERVICE).await
    }

    pub async fn stop_service(&self, request: &StopServiceRequest) -> Result<(), ApiError> {
        self.request::<serde_json::Value, _>(
            reqwest::Method::POST,
            routes::SERVICE_STOP,
            Some(request),
        )
        .await?;
        Ok(())
    }
    pub async fn settings(&self) -> Result<Settings, ApiError> {
        self.get(routes::SETTINGS).await
    }
    pub async fn history_usage(&self) -> Result<HistoryUsage, ApiError> {
        self.get(routes::HISTORY).await
    }
    pub async fn preview_history_cleanup(
        &self,
        request: &PreviewHistoryCleanupRequest,
    ) -> Result<HistoryCleanupPreview, ApiError> {
        self.request(
            reqwest::Method::POST,
            routes::HISTORY_PREVIEW,
            Some(request),
        )
        .await
    }
    pub async fn cleanup_history(
        &self,
        request: &CleanupHistoryRequest,
    ) -> Result<HistoryCleanupResult, ApiError> {
        self.request(
            reqwest::Method::POST,
            routes::HISTORY_CLEANUP,
            Some(request),
        )
        .await
    }
    pub async fn save_settings(&self, settings: &Settings) -> Result<Settings, ApiError> {
        self.request(reqwest::Method::PUT, routes::SETTINGS, Some(settings))
            .await
    }
    pub async fn clis(&self) -> Result<Vec<CliStatus>, ApiError> {
        self.get(routes::CLIS).await
    }
    pub async fn agents(&self) -> Result<Vec<AgentStatus>, ApiError> {
        self.get(routes::AGENTS).await
    }
    pub async fn discover_executables(
        &self,
        request: &DiscoverExecutablesRequest,
    ) -> Result<ExecutableCandidates, ApiError> {
        self.post_with_timeout(routes::CLI_EXECUTABLES, request, Duration::from_secs(150))
            .await
    }
    async fn post_with_timeout<T: DeserializeOwned, B: Serialize>(
        &self,
        route: &str,
        body: &B,
        timeout: Duration,
    ) -> Result<T, ApiError> {
        self.send(self.post_request(route, body, timeout).await?, None)
            .await
    }

    async fn post_request<B: Serialize>(
        &self,
        route: &str,
        body: &B,
        timeout: Duration,
    ) -> Result<reqwest::RequestBuilder, ApiError> {
        Ok(self
            .current_request(reqwest::Method::POST, route)
            .await?
            .timeout(timeout)
            .json(body))
    }
    pub async fn connections(&self) -> Result<Vec<McpClientStatus>, ApiError> {
        self.get(routes::CONNECTIONS).await
    }
    pub async fn current_connections(&self) -> Result<Vec<McpClientStatus>, ApiError> {
        self.get_query(
            routes::CONNECTIONS,
            &routes::ConnectionsQuery {
                refresh: Some(false),
            },
        )
        .await
    }
    pub async fn discover_cli_models(
        &self,
        request: &DiscoverCliModelsRequest,
    ) -> Result<CliModelCatalog, ApiError> {
        self.request(reqwest::Method::POST, routes::CLI_MODELS, Some(request))
            .await
    }
    pub async fn cli_login(&self, request: &CliLoginRequest) -> Result<CliLoginResult, ApiError> {
        let request = self
            .post_request(routes::CLI_LOGIN, request, Duration::from_secs(360))
            .await?;
        self.send(
            request,
            Some(ApiError::new(
                "cli_login_route_unavailable",
                "The running Pivor service does not support CLI sign-in. Restart the service after active tasks finish",
            )),
        )
        .await
    }
    pub async fn cli_account(
        &self,
        request: &CliAccountRequest,
    ) -> Result<Option<String>, ApiError> {
        self.cli_account_request(routes::CLI_ACCOUNT, request).await
    }
    pub async fn cli_logout(&self, request: &CliAccountRequest) -> Result<(), ApiError> {
        self.cli_account_request(routes::CLI_LOGOUT, request).await
    }
    async fn cli_account_request<T: serde::de::DeserializeOwned>(
        &self,
        route: &str,
        request: &CliAccountRequest,
    ) -> Result<T, ApiError> {
        let request = self
            .post_request(route, request, Duration::from_secs(25))
            .await?;
        self.send(
            request,
            Some(ApiError::new(
                "cli_account_route_unavailable",
                "The running Pivor service does not support CLI account management",
            )),
        )
        .await
    }
    pub async fn cli_models(
        &self,
        request: &CliModelsRequest,
    ) -> Result<CliModelCatalog, ApiError> {
        let cli = self
            .settings()
            .await?
            .clis
            .into_iter()
            .find(|cli| cli.id == request.cli_id)
            .ok_or_else(|| ApiError::new("cli_unavailable", "This CLI is not configured"))?;
        self.discover_cli_models(&DiscoverCliModelsRequest {
            cli_id: cli.id,
            executable: cli.executable,
            refresh: request.refresh,
            model: request.model.clone(),
        })
        .await
    }
    pub async fn install_mcp(
        &self,
        request: &InstallMcpRequest,
    ) -> Result<InstallMcpResult, ApiError> {
        self.request(
            reqwest::Method::POST,
            routes::CONNECTIONS_INSTALL,
            Some(request),
        )
        .await
    }
    pub async fn tasks(&self) -> Result<Vec<TaskRecord>, ApiError> {
        self.get(routes::TASKS).await
    }
    pub async fn tasks_by_kind(&self, kind: TaskKind) -> Result<Vec<TaskRecord>, ApiError> {
        self.get_query(
            routes::TASKS,
            &routes::TaskListQuery {
                active: None,
                kind: Some(kind),
            },
        )
        .await
    }
    pub async fn active_tasks(&self) -> Result<Vec<TaskRecord>, ApiError> {
        self.get_query(routes::TASKS, &ACTIVE_TASKS_QUERY).await
    }
    async fn active_task_summaries(
        &self,
        discovery: &Discovery,
    ) -> Result<Vec<TaskActivitySummary>, ApiError> {
        let tasks: Vec<TaskRecord> = self
            .send(
                self.authenticated_request(discovery, reqwest::Method::GET, routes::TASKS)?
                    .query(&ACTIVE_TASKS_QUERY),
                None,
            )
            .await?;
        Ok(tasks.into_iter().map(TaskActivitySummary::from).collect())
    }
    pub async fn check_mcp(
        &self,
        request: &DiagnoseMcpRequest,
    ) -> Result<McpClientStatus, ApiError> {
        self.request(
            reqwest::Method::POST,
            routes::CONNECTIONS_CHECK,
            Some(request),
        )
        .await
    }
    pub async fn record_connection(&self, event: &McpConnectionEvent) -> Result<(), ApiError> {
        self.request::<serde_json::Value, _>(
            reqwest::Method::POST,
            routes::CONNECTIONS_RECORD,
            Some(event),
        )
        .await?;
        Ok(())
    }
    pub async fn connection_history(&self) -> Result<Vec<McpConnectionRecord>, ApiError> {
        self.get(routes::CONNECTIONS_HISTORY).await
    }
    pub async fn sessions(&self, request: &ListSessionsRequest) -> Result<SessionList, ApiError> {
        self.sessions_by_kind(request, TaskKind::Standard).await
    }
    pub async fn sessions_by_kind(
        &self,
        request: &ListSessionsRequest,
        kind: TaskKind,
    ) -> Result<SessionList, ApiError> {
        self.get_with_kind(routes::SESSIONS, Some(kind), request)
            .await
    }
    pub async fn session(&self, request: &GetSessionRequest) -> Result<SessionDetail, ApiError> {
        self.session_by_kind(request, TaskKind::Standard).await
    }
    pub async fn session_by_kind(
        &self,
        request: &GetSessionRequest,
        kind: TaskKind,
    ) -> Result<SessionDetail, ApiError> {
        let path = session_path(routes::SESSION, &request.session_id)?;
        self.get_with_kind(
            &path,
            Some(kind),
            &SessionPageRequest {
                cursor: request.cursor.clone(),
                limit: request.limit,
            },
        )
        .await
    }
    pub async fn session_worktree(&self, id: &str) -> Result<SessionWorktreeStatus, ApiError> {
        self.get(&session_path(routes::SESSION_WORKTREE, id)?).await
    }
    pub async fn cleanup_session_worktree(
        &self,
        id: &str,
        request: &CleanupWorktreeRequest,
    ) -> Result<(), ApiError> {
        self.request(
            reqwest::Method::POST,
            &session_path(routes::SESSION_WORKTREE_CLEANUP, id)?,
            Some(request),
        )
        .await
    }
    pub async fn start(&self, request: &StartTaskRequest) -> Result<TaskRecord, ApiError> {
        self.post_with_timeout(routes::TASKS, request, Duration::from_secs(90))
            .await
    }
    pub async fn task(&self, id: &str) -> Result<TaskRecord, ApiError> {
        self.get(&task_path(routes::TASK, id)?).await
    }
    pub async fn task_diff(&self, id: &str) -> Result<TaskDiffSummary, ApiError> {
        self.get(&task_path(routes::TASK_DIFF, id)?).await
    }
    pub async fn task_view(&self, id: &str, query: &TaskQuery) -> Result<TaskRecord, ApiError> {
        self.task_view_with_kind(id, query, None).await
    }
    pub async fn task_view_with_kind(
        &self,
        id: &str,
        query: &TaskQuery,
        kind: Option<TaskKind>,
    ) -> Result<TaskRecord, ApiError> {
        self.get_with_kind(&task_path(routes::TASK, id)?, kind, query)
            .await
    }
    pub async fn resume(&self, request: &ResumeTaskRequest) -> Result<TaskRecord, ApiError> {
        self.post_with_timeout(
            &task_path(routes::TASK_RESUME, &request.task_id)?,
            request,
            Duration::from_secs(90),
        )
        .await
    }
    pub async fn handoff(&self, request: &HandoffTaskRequest) -> Result<TaskRecord, ApiError> {
        self.post_with_timeout(
            &task_path(routes::TASK_HANDOFF, &request.source_task_id)?,
            request,
            Duration::from_secs(90),
        )
        .await
    }
    pub async fn answer_approval(
        &self,
        id: &str,
        response: &ApprovalResponse,
    ) -> Result<(), ApiError> {
        self.request(
            reqwest::Method::POST,
            &task_path(routes::TASK_APPROVAL, id)?,
            Some(response),
        )
        .await
    }

    pub async fn cancel(&self, id: &str) -> Result<TaskRecord, ApiError> {
        self.cancel_with_kind(id, None).await
    }
    pub async fn cancel_with_kind(
        &self,
        id: &str,
        kind: Option<TaskKind>,
    ) -> Result<TaskRecord, ApiError> {
        let path = task_path(routes::TASK_CANCEL, id)?;
        let request = self
            .current_request(reqwest::Method::POST, &path)
            .await?
            .query(&routes::TaskKindQuery { kind });
        self.send(request, None).await
    }
    pub async fn wait(&self, request: &WaitTaskRequest) -> Result<TaskRecord, ApiError> {
        self.wait_with_kind(request, None).await
    }
    pub async fn wait_with_kind(
        &self,
        request: &WaitTaskRequest,
        kind: Option<TaskKind>,
    ) -> Result<TaskRecord, ApiError> {
        let path = task_path(routes::TASK_WAIT, &request.task_id)?;
        let request = self
            .post_request(&path, request, Duration::from_secs(70))
            .await?
            .query(&routes::TaskKindQuery { kind });
        self.send(request, None).await
    }
    async fn stop_verified(&self, health: Health, cancel_active: bool) -> Result<String, ApiError> {
        if health.active_tasks > 0 && !cancel_active {
            return Err(ApiError::new(
                "active_tasks_running",
                "Tasks are running. Let them finish or use pivor stop --cancel-active to cancel them",
            ));
        }
        let active_task_ids = if cancel_active {
            self.active_tasks()
                .await?
                .into_iter()
                .map(|task| task.id)
                .collect()
        } else {
            Vec::new()
        };
        self.stop_service(&StopServiceRequest {
            instance_id: health.instance_id.clone(),
            active_task_ids,
        })
        .await?;
        Ok(health.instance_id)
    }
    pub async fn shutdown(&self) -> Result<(), ApiError> {
        self.stop_verified(self.health().await?, true)
            .await
            .map(|_| ())
    }
    async fn get<T: DeserializeOwned>(&self, route: &str) -> Result<T, ApiError> {
        self.request::<T, ()>(reqwest::Method::GET, route, None)
            .await
    }
    async fn get_query<T: DeserializeOwned, Q: Serialize>(
        &self,
        route: &str,
        query: &Q,
    ) -> Result<T, ApiError> {
        let request = self.current_request(reqwest::Method::GET, route).await?;
        self.send(request.query(query), None).await
    }

    async fn get_with_kind<T: DeserializeOwned, Q: Serialize>(
        &self,
        route: &str,
        kind: Option<TaskKind>,
        query: &Q,
    ) -> Result<T, ApiError> {
        let request = self
            .current_request(reqwest::Method::GET, route)
            .await?
            .query(&routes::TaskKindQuery { kind })
            .query(query);
        self.send(request, None).await
    }
}

fn task_path(template: &str, id: &str) -> Result<String, ApiError> {
    Ok(template.replacen("{id}", valid_id(id)?, 1))
}

fn session_path(template: &str, id: &str) -> Result<String, ApiError> {
    Ok(template.replacen("{id}", valid_session_id(id)?, 1))
}

fn valid_session_id(id: &str) -> Result<&str, ApiError> {
    valid_id(id).map_err(|_| ApiError::new("invalid_session_id", "Invalid session ID"))
}

fn valid_id(id: &str) -> Result<&str, ApiError> {
    if !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        Ok(id)
    } else {
        Err(ApiError::new("invalid_task_id", "Invalid task ID"))
    }
}

#[cfg(test)]
mod request_tests;
#[cfg(test)]
mod service_stop_tests;
