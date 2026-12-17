#![cfg(feature = "test-fixtures")]
use pivor_client::ServiceClient;
use pivor_core::*;
use pivor_service::mcp::tools_match_contract;
use rmcp::{
    RoleClient, ServiceExt, model::CallToolRequestParams, service::RunningService,
    transport::StreamableHttpClientTransport,
};
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};

struct Harness {
    dir: tempfile::TempDir,
    ipc: IpcDirectory,
    workspace: PathBuf,
    client: ServiceClient,
    server: tokio::task::JoinHandle<Result<(), ApiError>>,
}

struct IpcDirectory(PathBuf);

impl Drop for IpcDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Harness {
    async fn new() -> Self {
        Self::with_prerequisite(None).await
    }
    async fn with_prerequisite(prompt: Option<&str>) -> Self {
        Self::with_execution_options(prompt, None).await
    }
    async fn with_execution_options(
        prompt: Option<&str>,
        summary_timeout: Option<Duration>,
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        let data = dir.path().join("data");
        let data_dir = data.clone();
        let prompt = prompt.map(str::to_owned);
        let server = tokio::spawn(async move {
            match (prompt, summary_timeout) {
                (Some(prompt), _) => {
                    pivor_service::serve_with_fixture_prerequisite(data_dir, prompt).await
                }
                (None, Some(timeout)) => {
                    pivor_service::serve_with_fixture_summary_timeout(data_dir, timeout).await
                }
                (None, None) => pivor_service::serve(data_dir).await,
            }
        });
        let client = connect(&data).await;
        let ipc = IpcDirectory(pivor_service::ipc_dir(&data));
        let mut settings = Settings {
            restrict_workspaces: true,
            workspaces: vec![workspace.to_string_lossy().into_owned()],
            ..Default::default()
        };
        for cli in &mut settings.clis {
            cli.executable = env!("CARGO_BIN_EXE_pivor-test-agent").into();
            cli.enabled = true;
        }
        client.save_settings(&settings).await.unwrap();
        Self {
            dir,
            ipc,
            workspace,
            client,
            server,
        }
    }
    fn request(&self, prompt: &str) -> StartTaskRequest {
        StartTaskRequest {
            cli_id: Some(CliId::Codex),
            agent_id: None,
            cwd: self.workspace.to_string_lossy().into_owned(),
            worktree: None,
            prompt: prompt.into(),
            files: None,
            output_schema: None,
            timeout_secs: Some(10),
            idempotency_key: None,
            model: None,
            reasoning_effort: None,
            permission: None,
            caller: None,
        }
    }
    fn continuation(&self, task_id: &str, prompt: &str) -> ResumeTaskRequest {
        ResumeTaskRequest {
            task_id: task_id.into(),
            prompt: prompt.into(),
            files: None,
            output_schema: None,
            timeout_secs: Some(10),
            idempotency_key: None,
            model: None,
            reasoning_effort: None,
            permission: None,
            caller: None,
        }
    }
    async fn finished(&self, id: &str) -> TaskRecord {
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let task = self
                    .client
                    .wait(&WaitTaskRequest {
                        task_id: id.into(),
                        timeout_secs: Some(2),
                    })
                    .await
                    .unwrap();
                if task.state.is_terminal() {
                    return task;
                }
            }
        })
        .await
        .unwrap()
    }
    async fn completion(&self, id: &str) -> Value {
        tokio::time::timeout(Duration::from_secs(2), async {
            let path = self.ipc.0.join(format!("{id}.done"));
            loop {
                match tokio::fs::read(&path).await {
                    Ok(bytes) => return serde_json::from_slice(&bytes).unwrap(),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    Err(error) => panic!("{error}"),
                }
            }
        })
        .await
        .unwrap()
    }
    async fn mcp(&self) -> RunningService<RoleClient, ()> {
        self.mcp_with(()).await
    }
    async fn mcp_with<C: rmcp::ClientHandler>(&self, client: C) -> RunningService<RoleClient, C> {
        static HTTP_TEST_TLS: std::sync::Once = std::sync::Once::new();
        HTTP_TEST_TLS.call_once(|| {
            let _ = rustls::ClientConfig::builder();
        });
        let discovery: Discovery = serde_json::from_slice(
            &std::fs::read(self.dir.path().join("data/runtime.json")).unwrap(),
        )
        .unwrap();
        let config =
            rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig::with_uri(
                format!("{}/mcp", discovery.endpoint),
            )
            .auth_header(discovery.mcp_token);
        client
            .serve(StreamableHttpClientTransport::from_config(config))
            .await
            .unwrap()
    }
    async fn close(self) {
        self.client.shutdown().await.unwrap();
        self.server.await.unwrap().unwrap();
    }
}

async fn connect(path: &std::path::Path) -> ServiceClient {
    for _ in 0..500 {
        if let Ok(client) = ServiceClient::discover(path).await {
            return client;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("service did not start")
}

async fn wait_until_running(client: &ServiceClient, id: &str) {
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            if client.task(id).await.unwrap().state == TaskState::Running {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
}

async fn wait_for_cleanup_preview(
    client: &ServiceClient,
    task_count: u32,
) -> HistoryCleanupPreview {
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            let preview = client
                .preview_history_cleanup(&PreviewHistoryCleanupRequest { older_than_days: 0 })
                .await
                .unwrap();
            if preview.task_count == task_count {
                return preview;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap()
}

mod adapters;
mod agents;
mod approvals;
mod context_summary;
mod context_summary_cancellation;
mod handoff;
mod handoff_context;
mod history;
mod inputs;
mod mcp_parity;
mod models;
mod output;
mod scheduling;
mod service;
mod sessions;
mod settings;
mod task_dependencies;
mod task_kinds;
mod worktrees;

fn initialize_git_repository(path: &std::path::Path) {
    std::fs::create_dir_all(path).unwrap();
    for arguments in [
        vec!["-C", path.to_str().unwrap(), "init", "-q"],
        vec![
            "-C",
            path.to_str().unwrap(),
            "config",
            "user.email",
            "pivor@example.test",
        ],
        vec![
            "-C",
            path.to_str().unwrap(),
            "config",
            "user.name",
            "Pivor Test",
        ],
    ] {
        assert!(
            std::process::Command::new("git")
                .args(arguments)
                .status()
                .unwrap()
                .success()
        );
    }
    std::fs::write(path.join("README.md"), "fixture\n").unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["-C", path.to_str().unwrap(), "add", "README.md"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new("git")
            .args(["-C", path.to_str().unwrap(), "commit", "-qm", "initial"])
            .status()
            .unwrap()
            .success()
    );
}

fn fixture_arguments(cwd: &std::path::Path) -> Vec<String> {
    serde_json::from_slice(&std::fs::read(cwd.join("fixture-args.json")).unwrap()).unwrap()
}
