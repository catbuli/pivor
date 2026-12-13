use crate::executables::locations::representable;
use crate::{adapters, executables::ExecutableEnvironment};
use pivor_core::*;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

mod config;
mod inspection;
#[cfg(test)]
mod tests;

pub(crate) use config::server_key;
use config::{Installation, read_existing_file};

pub struct Connections {
    home: PathBuf,
    targets: HashMap<CliId, ConnectionTarget>,
    executable: PathBuf,
    data_dir: PathBuf,
    environment: Arc<ExecutableEnvironment>,
}

struct ConnectionTarget {
    path: PathBuf,
    plugins: Vec<adapters::PluginFile>,
    obsolete: Vec<PathBuf>,
    legacy: Vec<PathBuf>,
    detection: Vec<PathBuf>,
    shared: Option<PathBuf>,
    locations: McpLocations,
    variable: &'static str,
}

impl ConnectionTarget {
    fn new(id: CliId, environment: &ExecutableEnvironment) -> Self {
        let dirs = environment.directories(id);
        let root = &dirs.target;
        Self {
            path: adapters::mcp_config_path(id, root),
            plugins: adapters::plugin_files(id, root),
            obsolete: adapters::obsolete_plugin_files(id, root),
            legacy: adapters::legacy_cleanup_paths(id, root),
            detection: adapters::extra_detection_paths(id, root),
            shared: adapters::shared_config_path(id, root),
            locations: dirs.locations(),
            variable: dirs.target_variable,
        }
    }

    fn validate(&self, isolated: Option<&Path>) -> Result<(), ApiError> {
        if !representable(&self.path) {
            return Err(ApiError::new(
                "invalid_config",
                format!(
                    "Set {} to an absolute directory without control characters. Finish running tasks, restart the service and rescan",
                    self.variable
                ),
            ));
        }
        if let Some(home) = isolated {
            let paths = std::iter::once(&self.path)
                .chain(self.plugins.iter().map(|file| &file.path))
                .chain(&self.obsolete)
                .chain(&self.legacy)
                .chain(&self.shared)
                .chain(&self.detection);
            for path in paths {
                let mut parent = home.to_owned();
                let relative = path.strip_prefix(home).map_err(crate::internal)?;
                for component in relative.parent().into_iter().flat_map(Path::components) {
                    parent.push(component);
                    match parent.symlink_metadata() {
                        Ok(meta) if meta.is_symlink() => {
                            return Err(ApiError::new(
                                "invalid_config",
                                "Remove symbolic links from the isolated client directory and rescan",
                            ));
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
                        Err(error) => return Err(crate::internal(error)),
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }
}

impl Connections {
    pub fn new(
        data_dir: PathBuf,
        environment: Arc<ExecutableEnvironment>,
    ) -> Result<Self, ApiError> {
        let home = environment
            .isolated_home
            .clone()
            .or_else(|| environment.home.clone())
            .unwrap_or_default();
        let targets = CliId::ALL
            .into_iter()
            .map(|id| (id, ConnectionTarget::new(id, &environment)))
            .collect();
        Ok(Self {
            home,
            targets,
            executable: std::env::current_exe().map_err(crate::internal)?,
            data_dir,
            environment,
        })
    }

    fn path(&self, id: CliId) -> PathBuf {
        self.targets[&id].path.clone()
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
        if status.state == "invalid" {
            return Err(ApiError::new("invalid_config", status.detail));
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
        if !status.detected {
            return Err(ApiError::new("client_not_found", status.detail));
        }
        let target = &self.targets[&config.id];
        if target.locations.review_reason.is_some() && !request.confirm_target {
            return Err(ApiError::new(
                "mcp_target_confirmation_required",
                "Run pivor connect --scan, review the configuration and related files, then use --client with --confirm-config <absolute file path>. Upgrade or restart Pivor if the confirmation option is missing",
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
        for obsolete in &target.obsolete {
            let current = read_existing_file(obsolete)?;
            installation.prepare(obsolete.clone(), current, None, false)?;
        }
        for legacy in &target.legacy {
            let Ok(Some(legacy_bytes)) = read_existing_file(legacy) else {
                continue;
            };
            let Some(cleaned) = adapters::remove_legacy_mcp_entry(config.id, &legacy_bytes) else {
                continue;
            };
            installation.prepare(legacy.clone(), Some(legacy_bytes), Some(cleaned), true)?;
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
        if status.state == "invalid" {
            return Err(ApiError::new("invalid_config", status.detail));
        }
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
