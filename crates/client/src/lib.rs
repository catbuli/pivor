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

pub async fn ensure_service(data_dir: &Path, executable: &Path) -> Result<ServiceClient, ApiError> {
    match ServiceClient::discover(data_dir).await {
        Ok(client) => return Ok(client),
        Err(error) if error.code == "service_unavailable" => {}
        Err(error) if error.code == "incompatible_service" => {
            match stop_for_upgrade(data_dir).await {
                Ok(()) => {}
                Err(e) if e.code == "service_unavailable" => {}
                Err(e) => return Err(e),
            }
        }
        Err(error) => {
            let _ = app_log::append(
                data_dir,
                ServiceLogLevel::Error,
                "client/runtime",
                "Could not connect to the existing service",
                None,
            );
            return Err(error);
        }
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
    reap_detached_service_process(child);
    let result = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if let Ok(client) = ServiceClient::discover(data_dir).await {
                return client;
            }
        }
    })
    .await;
    match result {
        Ok(client) => {
            let _ = app_log::append(
                data_dir,
                ServiceLogLevel::Info,
                "client/runtime",
                "Background service ready",
                None,
            );
            Ok(client)
        }
        Err(_) => {
            let _ = app_log::append(
                data_dir,
                ServiceLogLevel::Error,
                "client/runtime",
                "Timed out starting the background service",
                Some("startup_timeout"),
            );
            Err(ApiError::new(
                "startup_failed",
                "Timed out starting the background service. Check pivor.log or service.stderr.log in the data directory",
            ))
        }
    }
}

const LEGACY_STOP_COMPAT_VERSION: u32 = 2;

async fn stop_for_upgrade(data_dir: &Path) -> Result<(), ApiError> {
    let discovery = ServiceClient::read_local_discovery(data_dir).await?;
    if discovery.api_version != LEGACY_STOP_COMPAT_VERSION {
        return Err(incompatible_service());
    }
    let client = ServiceClient::new(data_dir, discovery.clone())?;
    let health = client.verify_discovery(&discovery).await?;
    if health.active_tasks != 0 {
        return Err(ApiError::new(
            "active_tasks_running",
            "The previous service still has active tasks. Let them finish, then reconnect to upgrade",
        ));
    }
    let request = StopServiceRequest {
        instance_id: health.instance_id.clone(),
        active_task_ids: Vec::new(),
    };
    client
        .send::<serde_json::Value>(
            client
                .authenticated_request(&discovery, reqwest::Method::POST, "/service/stop")
                .json(&request),
        )
        .await?;
    wait_for_service_stop(data_dir, &health.instance_id).await
}

pub async fn stop_running_service(data_dir: &Path, cancel_active: bool) -> Result<(), ApiError> {
    let client = match ServiceClient::discover(data_dir).await {
        Ok(client) => client,
        Err(e) if e.code == "incompatible_service" => return stop_for_upgrade(data_dir).await,
        Err(e) => return Err(e),
    };
    let instance_id = client.stop_current(cancel_active).await?;
    wait_for_service_stop(data_dir, &instance_id).await
}

fn incompatible_service() -> ApiError {
    ApiError::new(
        "incompatible_service",
        "Incompatible local service address or version. Use a matching Pivor client",
    )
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
        .env("PIVOR_SERVICE_DETACHED", "1")
        .arg("--data-dir")
        .arg(data_dir)
        .arg("serve")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(log);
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
}

impl ServiceClient {
    pub async fn discover(data_dir: &Path) -> Result<Self, ApiError> {
        let discovery = Self::read_discovery(data_dir).await?;
        let client = Self::new(data_dir, discovery.clone())?;
        client.verify_discovery(&discovery).await?;
        Ok(client)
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
                    "Start the Pivor service before connecting",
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
            .send(self.authenticated_request(discovery, reqwest::Method::GET, "/health"))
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
            self.verify_discovery(&discovery).await?;
            *current = discovery;
        }
        Ok(current.clone())
    }

    fn authenticated_request(
        &self,
        discovery: &Discovery,
        method: reqwest::Method,
        route: &str,
    ) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}/api/v1{route}", discovery.endpoint))
            .bearer_auth(&discovery.token)
    }

    pub async fn request<T: DeserializeOwned, B: Serialize + ?Sized>(
        &self,
        method: reqwest::Method,
        route: &str,
        body: Option<&B>,
    ) -> Result<T, ApiError> {
        let discovery = self.current_discovery().await?;
        let mut request = self.authenticated_request(&discovery, method, route);
        if let Some(body) = body {
            request = request.json(body);
        }
        self.send(request).await
    }

    async fn send<T: DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<T, ApiError> {
        let response = request.send().await.map_err(|_| {
            ApiError::new(
                "service_unavailable",
                "Could not connect to the background service. Check its status",
            )
        })?;
        if !response.status().is_success() {
            return Err(response.json::<ApiError>().await.unwrap_or_else(|_| {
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
        self.get("/health").await
    }
    pub async fn service_status(&self) -> Result<ServiceStatus, ApiError> {
        self.get("/service").await
    }

    pub async fn stop_service(&self, request: &StopServiceRequest) -> Result<(), ApiError> {
        self.request::<serde_json::Value, _>(reqwest::Method::POST, "/service/stop", Some(request))
            .await?;
        Ok(())
    }
    pub async fn settings(&self) -> Result<Settings, ApiError> {
        self.get("/settings").await
    }
    pub async fn history_usage(&self) -> Result<HistoryUsage, ApiError> {
        self.get("/history").await
    }
    pub async fn preview_history_cleanup(
        &self,
        request: &PreviewHistoryCleanupRequest,
    ) -> Result<HistoryCleanupPreview, ApiError> {
        self.request(reqwest::Method::POST, "/history/preview", Some(request))
            .await
    }
    pub async fn cleanup_history(
        &self,
        request: &CleanupHistoryRequest,
    ) -> Result<HistoryCleanupResult, ApiError> {
        self.request(reqwest::Method::POST, "/history/cleanup", Some(request))
            .await
    }
    pub async fn save_settings(&self, settings: &Settings) -> Result<Settings, ApiError> {
        self.request(reqwest::Method::PUT, "/settings", Some(settings))
            .await
    }
    pub async fn agents(&self) -> Result<Vec<CliStatus>, ApiError> {
        self.get("/agents").await
    }
    pub async fn discover_executables(
        &self,
        request: &DiscoverExecutablesRequest,
    ) -> Result<ExecutableCandidates, ApiError> {
        self.post_with_timeout("/agents/executables", request, Duration::from_secs(150))
            .await
    }
    async fn post_with_timeout<T: DeserializeOwned, B: Serialize>(
        &self,
        route: &str,
        body: &B,
        timeout: Duration,
    ) -> Result<T, ApiError> {
        let discovery = self.current_discovery().await?;
        let request = self
            .authenticated_request(&discovery, reqwest::Method::POST, route)
            .timeout(timeout)
            .json(body);
        self.send(request).await
    }
    pub async fn connections(&self) -> Result<Vec<McpClientStatus>, ApiError> {
        self.get("/connections").await
    }
    pub async fn current_connections(&self) -> Result<Vec<McpClientStatus>, ApiError> {
        self.get("/connections?refresh=false").await
    }
    pub async fn discover_agent_models(
        &self,
        request: &DiscoverCliModelsRequest,
    ) -> Result<CliModelCatalog, ApiError> {
        self.request(reqwest::Method::POST, "/agents/models", Some(request))
            .await
    }
    pub async fn agent_models(
        &self,
        request: &CliModelsRequest,
    ) -> Result<CliModelCatalog, ApiError> {
        let agent = self
            .settings()
            .await?
            .agents
            .into_iter()
            .find(|agent| agent.id == request.cli_id)
            .ok_or_else(|| ApiError::new("agent_unavailable", "This Agent is not configured"))?;
        self.discover_agent_models(&DiscoverCliModelsRequest {
            cli_id: agent.id,
            executable: agent.executable,
            refresh: request.refresh,
        })
        .await
    }
    pub async fn install_mcp(
        &self,
        request: &InstallMcpRequest,
    ) -> Result<InstallMcpResult, ApiError> {
        self.request(reqwest::Method::POST, "/connections/install", Some(request))
            .await
    }
    pub async fn tasks(&self) -> Result<Vec<TaskRecord>, ApiError> {
        self.get("/tasks").await
    }
    pub async fn active_tasks(&self) -> Result<Vec<TaskRecord>, ApiError> {
        self.get("/tasks?active=true").await
    }
    pub async fn check_mcp(
        &self,
        request: &DiagnoseMcpRequest,
    ) -> Result<McpClientStatus, ApiError> {
        self.request(reqwest::Method::POST, "/connections/check", Some(request))
            .await
    }
    pub async fn record_connection(&self, event: &McpConnectionEvent) -> Result<(), ApiError> {
        self.request::<serde_json::Value, _>(
            reqwest::Method::POST,
            "/connections/record",
            Some(event),
        )
        .await?;
        Ok(())
    }
    pub async fn connection_history(&self) -> Result<Vec<McpConnectionRecord>, ApiError> {
        self.get("/connections/history").await
    }
    pub async fn sessions(&self, request: &ListSessionsRequest) -> Result<SessionList, ApiError> {
        self.get_query("/sessions", request).await
    }
    pub async fn session(&self, request: &GetSessionRequest) -> Result<SessionDetail, ApiError> {
        let id = valid_session_id(&request.session_id)?;
        self.get_query(
            &format!("/sessions/{id}"),
            &SessionPageRequest {
                cursor: request.cursor.clone(),
                limit: request.limit,
            },
        )
        .await
    }
    pub async fn session_worktree(&self, id: &str) -> Result<SessionWorktreeStatus, ApiError> {
        self.get(&format!("/sessions/{}/worktree", valid_session_id(id)?))
            .await
    }
    pub async fn cleanup_session_worktree(
        &self,
        id: &str,
        request: &CleanupWorktreeRequest,
    ) -> Result<(), ApiError> {
        self.request(
            reqwest::Method::POST,
            &format!("/sessions/{}/worktree/cleanup", valid_session_id(id)?),
            Some(request),
        )
        .await
    }
    pub async fn start(&self, request: &StartTaskRequest) -> Result<TaskRecord, ApiError> {
        self.post_with_timeout("/tasks", request, Duration::from_secs(90))
            .await
    }
    pub async fn task(&self, id: &str) -> Result<TaskRecord, ApiError> {
        self.get(&format!("/tasks/{}", valid_id(id)?)).await
    }
    pub async fn task_diff(&self, id: &str) -> Result<TaskDiffSummary, ApiError> {
        self.get(&format!("/tasks/{}/diff", valid_id(id)?)).await
    }
    pub async fn task_view(&self, id: &str, query: &TaskQuery) -> Result<TaskRecord, ApiError> {
        self.get_query(&format!("/tasks/{}", valid_id(id)?), query)
            .await
    }
    pub async fn resume(&self, request: &ResumeTaskRequest) -> Result<TaskRecord, ApiError> {
        self.post_with_timeout(
            &format!("/tasks/{}/resume", valid_id(&request.task_id)?),
            request,
            Duration::from_secs(90),
        )
        .await
    }
    pub async fn handoff(&self, request: &HandoffTaskRequest) -> Result<TaskRecord, ApiError> {
        self.post_with_timeout(
            &format!("/tasks/{}/handoff", valid_id(&request.source_task_id)?),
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
            &format!("/tasks/{}/approval", valid_id(id)?),
            Some(response),
        )
        .await
    }

    pub async fn cancel(&self, id: &str) -> Result<TaskRecord, ApiError> {
        self.request::<TaskRecord, ()>(
            reqwest::Method::POST,
            &format!("/tasks/{}/cancel", valid_id(id)?),
            None,
        )
        .await
    }
    pub async fn wait(&self, request: &WaitTaskRequest) -> Result<TaskRecord, ApiError> {
        self.request(
            reqwest::Method::POST,
            &format!("/tasks/{}/wait", valid_id(&request.task_id)?),
            Some(request),
        )
        .await
    }
    async fn stop_current(&self, cancel_active: bool) -> Result<String, ApiError> {
        let health = self.health().await?;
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
        self.stop_current(true).await.map(|_| ())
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
        let discovery = self.current_discovery().await?;
        self.send(
            self.authenticated_request(&discovery, reqwest::Method::GET, route)
                .query(query),
        )
        .await
    }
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
mod service_stop_tests;
