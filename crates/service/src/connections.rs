use crate::{adapters, executables::ExecutableEnvironment};
use pivor_core::*;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};

mod config;
mod inspection;
#[cfg(test)]
mod tests;

pub(crate) use config::server_key;
use config::{Installation, read_existing_file};

pub struct Connections {
    home: PathBuf,
    isolated: bool,
    config_paths: [(CliId, PathBuf); CliId::ALL.len()],
    executable: PathBuf,
    data_dir: PathBuf,
    environment: Arc<ExecutableEnvironment>,
}

impl Connections {
    pub fn new(
        data_dir: PathBuf,
        environment: Arc<ExecutableEnvironment>,
    ) -> Result<Self, ApiError> {
        let isolated_home = std::env::var_os("PIVOR_CLIENT_HOME").map(PathBuf::from);
        let home = isolated_home
            .clone()
            .or_else(|| directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf()))
            .ok_or_else(|| {
                ApiError::new(
                    "client_home_unavailable",
                    "Could not locate the home directory",
                )
            })?;
        let isolated = isolated_home.is_some();
        let config_paths =
            CliId::ALL.map(|id| (id, adapters::mcp_config_path(id, &home, isolated)));
        Ok(Self {
            home,
            isolated,
            config_paths,
            executable: std::env::current_exe().map_err(crate::internal)?,
            data_dir,
            environment,
        })
    }

    fn path(&self, id: CliId) -> PathBuf {
        self.config_paths
            .iter()
            .find(|(client, _)| *client == id)
            .unwrap()
            .1
            .clone()
    }

    fn server(&self, id: CliId) -> Value {
        let mut server = self.legacy_server();
        let args = server["args"].as_array_mut().unwrap();
        args.push(json!("--client"));
        args.push(json!(id));
        server
    }

    fn legacy_server(&self) -> Value {
        json!({"command": self.executable, "args": ["--data-dir", self.data_dir.to_string_lossy(), "mcp"]})
    }

    fn matches_legacy(&self, id: CliId, bytes: &[u8]) -> bool {
        matches!(
            adapters::merge_mcp_config(id, bytes, &self.legacy_server(), false),
            Ok((_, false))
        )
    }

    pub fn install(
        &self,
        settings: &Settings,
        request: InstallMcpRequest,
    ) -> Result<InstallMcpResult, ApiError> {
        let config = settings
            .agents
            .iter()
            .find(|config| config.id == request.target_cli_id)
            .ok_or_else(|| ApiError::new("unknown_client", "This client is not supported"))?;
        let status = self.inspect(config);
        if !status.detected {
            return Err(ApiError::new("client_not_found", status.detail));
        }
        let path = self.path(config.id);
        let snapshot = self.snapshot(config.id)?;
        let original = snapshot.original;
        if snapshot.revision != request.expected_revision {
            return Err(ApiError::new(
                "config_changed",
                "The configuration changed after the scan. Rescan before installing",
            ));
        }
        let (bytes, merged) = adapters::merge_mcp_config(
            config.id,
            &snapshot.effective,
            &self.server(config.id),
            request.replace || self.matches_legacy(config.id, &snapshot.effective),
        )?;
        let mut installation = Installation::default();
        if merged || snapshot.effective != original {
            let current = read_existing_file(&path)?;
            if current.as_deref().unwrap_or_default() != original {
                return Err(ApiError::new(
                    "config_changed",
                    "The configuration changed. Rescan before installing",
                ));
            }
            installation.prepare(path, current, Some(bytes), true)?;
        }
        for (file, current) in snapshot.plugin_files {
            installation.prepare(
                file.path,
                current,
                Some(file.contents),
                file.backup_on_replace,
            )?;
        }
        for obsolete in adapters::obsolete_plugin_files(config.id, &self.home) {
            let current = read_existing_file(&obsolete)?;
            installation.prepare(obsolete, current, None, false)?;
        }
        for legacy in adapters::legacy_cleanup_paths(config.id, &self.home) {
            let Ok(Some(legacy_bytes)) = read_existing_file(&legacy) else {
                continue;
            };
            let Some(cleaned) = adapters::remove_legacy_mcp_entry(config.id, &legacy_bytes) else {
                continue;
            };
            installation.prepare(legacy, Some(legacy_bytes), Some(cleaned), true)?;
        }
        if self.snapshot(config.id)?.revision != request.expected_revision {
            return Err(ApiError::new(
                "config_changed",
                "The connection files changed. Rescan before installing",
            ));
        }
        let changed = installation.changed();
        let client = installation.commit(|| {
            let client = self.inspect(config);
            if !client.tracks_client {
                return Err(ApiError::new(
                    "install_verification_failed",
                    "Could not verify the installed connection files. Rescan and check the existing backups",
                ));
            }
            Ok(client)
        })?;
        let backup_path = installation.finish();
        Ok(InstallMcpResult {
            client,
            changed,
            backup_path,
        })
    }

    pub fn diagnostic_target(
        &self,
        settings: &Settings,
        request: &DiagnoseMcpRequest,
    ) -> Result<(McpClientStatus, Value), ApiError> {
        let config = settings
            .agents
            .iter()
            .find(|config| config.id == request.target_cli_id)
            .ok_or_else(|| ApiError::new("unknown_client", "This client is not supported"))?;
        let status = self.inspect(config);
        if status.revision != request.expected_revision {
            return Err(ApiError::new(
                "config_changed",
                "The configuration changed after the scan. Rescan before checking",
            ));
        }
        if status.state != "installed" {
            return Err(ApiError::new(
                "mcp_not_installed",
                "Install a matching Pivor configuration before checking the connection",
            ));
        }
        let current_server = self.server(config.id);
        let server = if status.config_key.as_deref() == Some(server_key(&current_server).as_str()) {
            current_server
        } else {
            self.legacy_server()
        };
        Ok((status, server))
    }
}
