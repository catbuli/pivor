use super::TaskManager;
use crate::{
    connections::Connections,
    diagnostics, internal, log_operation_failure,
    service_log::{self, record},
};
use pivor_core::*;

impl TaskManager {
    pub(crate) async fn scan_connections(
        &self,
        refresh: bool,
    ) -> Result<Vec<McpClientStatus>, ApiError> {
        async {
            let settings = self.settings().await?;
            let environment = self.executable_environment(refresh).await;
            let data_dir = self.0.data_dir.clone();
            let mut clients = service_log::spawn_blocking(move || {
                Ok::<_, ApiError>(Connections::new(data_dir, environment)?.scan(&settings))
            })
            .await
            .map_err(internal)??;
            diagnostics::enrich(&self.0.store, &mut clients).await?;
            Ok(clients)
        }
        .await
        .inspect_err(|error| log_operation_failure("service/mcp", "MCP client scan failed", error))
    }

    pub(crate) async fn install_connection(
        &self,
        request: InstallMcpRequest,
    ) -> Result<InstallMcpResult, ApiError> {
        async {
            let target_cli_id = request.target_cli_id;
            let guard = self.0.connection_lock.clone().lock_owned().await;
            let settings = self.settings().await?;
            let environment = self.executable_environment(false).await;
            let data_dir = self.0.data_dir.clone();
            let mut result = service_log::spawn_blocking(move || {
                let _guard = guard;
                Connections::new(data_dir, environment)?.install(&settings, request)
            })
            .await
            .map_err(internal)??;
            diagnostics::enrich(&self.0.store, std::slice::from_mut(&mut result.client)).await?;
            record(
                ServiceLogLevel::Info,
                "service/mcp",
                "MCP installation complete",
                Some(format!(
                    "{} | Configuration changed: {}",
                    target_cli_id.display_name(),
                    result.changed
                )),
            );
            Ok(result)
        }
        .await
        .inspect_err(|error| {
            log_operation_failure("service/mcp", "MCP installation did not complete", error);
        })
    }

    pub(crate) async fn check_connection(
        &self,
        request: DiagnoseMcpRequest,
    ) -> Result<McpClientStatus, ApiError> {
        async {
            let target_cli_id = request.target_cli_id;
            let guard = self.0.connection_lock.clone().lock_owned().await;
            let settings = self.settings().await?;
            let environment = self.executable_environment(false).await;
            let (client, _guard) = diagnostics::check(
                &self.0.store,
                self.0.data_dir.clone(),
                settings,
                request,
                environment,
                guard,
            )
            .await?;
            let passed = client
                .diagnostics
                .protocol
                .as_ref()
                .is_some_and(|check| check.passed);
            let (level, message) = if passed {
                (ServiceLogLevel::Info, "MCP protocol check passed")
            } else {
                (ServiceLogLevel::Warn, "MCP protocol check failed")
            };
            record(
                level,
                "service/mcp",
                message,
                Some(target_cli_id.display_name().into()),
            );
            Ok(client)
        }
        .await
        .inspect_err(|error| {
            log_operation_failure("service/mcp", "MCP diagnostics did not complete", error);
        })
    }

    pub(crate) async fn connection_history(&self) -> Result<Vec<McpConnectionRecord>, ApiError> {
        self.0.store.connection_history().await
    }
}
