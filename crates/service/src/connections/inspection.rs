use super::{
    Connections,
    config::{ConfigContents, read_config, read_existing_file, server_key},
};
use crate::adapters;
use pivor_core::*;
use std::path::PathBuf;

impl Connections {
    fn other_command(&self, id: CliId, bytes: &[u8]) -> Option<String> {
        let command = adapters::configured_mcp_command(id, bytes)?;
        let path = std::path::Path::new(&command);
        if !crate::executables::locations::representable(path) || path == self.executable {
            return None;
        }
        let mut expected = self.server(id);
        expected["command"] = serde_json::json!(command);
        matches!(
            adapters::merge_mcp_config(id, bytes, &expected, false),
            Ok((_, false))
        )
        .then_some(command)
    }

    fn mcp_check_item(&self, id: CliId) -> McpCheckItem {
        let path = self.path(id);
        let mut item = McpCheckItem {
            id: "mcp_config".into(),
            label: adapters::mcp_item_label(id).into(),
            state: McpCheckItemState::Invalid,
            path: Some(path.to_string_lossy().into_owned()),
            detail: String::new(),
        };
        let mut shared_loaded = false;
        match self.load_config(id) {
            Ok(ConfigContents {
                original,
                effective,
                shared,
            }) => {
                let (state, detail) =
                    match adapters::merge_mcp_config(id, &effective, &self.server(id), false) {
                        Ok((_, false)) => (
                            McpCheckItemState::Ready,
                            "The pivor MCP entry matches the current configuration and includes a client identifier".into(),
                        ),
                        Ok((_, true)) => (
                            McpCheckItemState::Missing,
                            "The pivor MCP entry has not been installed".into(),
                        ),
                        Err(error)
                            if error.code == "mcp_conflict"
                                && self.matches_legacy(id, &effective) =>
                        {
                            (
                                McpCheckItemState::Outdated,
                                "An older pivor MCP entry is installed. Update the connection to add the client identifier"
                                    .into(),
                            )
                        }
                        Err(error) => (
                            if error.code == "mcp_conflict" {
                                McpCheckItemState::Conflict
                            } else {
                                McpCheckItemState::Invalid
                            },
                            error.message,
                        ),
                    };
                item.state = state;
                item.detail = detail;
                shared_loaded = !shared.is_empty() && effective != original.unwrap_or_default();
            }
            Err(error) => item.detail = error.message,
        }
        adapters::decorate_mcp_item(id, &self.home, shared_loaded, &mut item);
        item
    }

    fn check_items(&self, id: CliId) -> Vec<McpCheckItem> {
        let mut items = vec![self.mcp_check_item(id)];
        for file in &self.targets[&id].plugins {
            let (state, detail) = match read_existing_file(&file.path) {
                Ok(Some(current)) if current == file.contents => {
                    (McpCheckItemState::Ready, "The file matches the current template".into())
                }
                Ok(None) => (
                    McpCheckItemState::Missing,
                    "The file is missing. Update the connection to install it".into(),
                ),
                Ok(Some(_)) => (
                    McpCheckItemState::Outdated,
                    "The file differs from the current template. Update the connection to replace it".into(),
                ),
                Err(error) => (McpCheckItemState::Invalid, error.message),
            };
            items.push(McpCheckItem {
                id: file.id.into(),
                label: file.label.into(),
                state,
                path: Some(file.path.to_string_lossy().into_owned()),
                detail,
            });
        }
        for obsolete in &self.targets[&id].obsolete {
            if obsolete.symlink_metadata().is_err() {
                continue;
            }
            let (state, detail) = match read_config(obsolete) {
                Ok(_) => (
                    McpCheckItemState::Outdated,
                    "Legacy plugin files found. Updating the connection removes them automatically"
                        .into(),
                ),
                Err(error) => (McpCheckItemState::Invalid, error.message),
            };
            items.push(McpCheckItem {
                id: "obsolete_plugin_files".into(),
                label: "Legacy plugin file cleanup".into(),
                state,
                path: Some(obsolete.to_string_lossy().into_owned()),
                detail,
            });
        }
        let legacy_paths = &self.targets[&id].legacy;
        if !legacy_paths.is_empty() {
            let duplicates: Vec<&PathBuf> = legacy_paths
                .iter()
                .filter(|path| {
                    read_config(path)
                        .ok()
                        .is_some_and(|bytes| adapters::has_legacy_cleanup(id, &bytes))
                })
                .collect();
            items.push(McpCheckItem {
                id: "legacy_global_dedup".into(),
                label: "Legacy global configuration cleanup".into(),
                state: if duplicates.is_empty() {
                    McpCheckItemState::Ready
                } else {
                    McpCheckItemState::Outdated
                },
                path: (!duplicates.is_empty()).then(|| {
                    duplicates
                        .iter()
                        .map(|path| path.to_string_lossy())
                        .collect::<Vec<_>>()
                        .join("\n")
                }),
                detail: if duplicates.is_empty() {
                    "No duplicate pivor entries in the legacy global configuration".into()
                } else {
                    "Duplicate pivor entries remain in the legacy global configuration. Updating the connection backs up and removes them automatically".into()
                },
            });
        }
        items
    }

    pub fn scan(&self, settings: &Settings) -> Vec<McpClientStatus> {
        settings
            .agents
            .iter()
            .map(|config| self.inspect(config))
            .collect()
    }

    pub(super) fn inspect(&self, config: &CliConfig) -> McpClientStatus {
        let path = self.path(config.id);
        let executable = self.environment.resolve(config.id, &config.executable);
        let target = &self.targets[&config.id];
        let validation = target.validate(self.environment.isolated_home.as_deref());
        let detected = executable.is_some()
            || validation.is_ok()
                && (path.symlink_metadata().is_ok()
                    || target
                        .detection
                        .iter()
                        .any(|candidate| candidate.symlink_metadata().is_ok()));
        let mut status = McpClientStatus {
            id: config.id,
            detected,
            executable: executable.map(|path| path.to_string_lossy().into_owned()),
            config_path: String::new(),
            mcp_command: self.executable.to_str().map(str::to_owned),
            other_mcp_command: None,
            locations: Some(target.locations.clone()),
            revision: String::new(),
            state: "missing".into(),
            detail: "No CLI or configuration file found. Set the CLI path in Agent settings".into(),
            items: Vec::new(),
            tracks_client: false,
            config_key: None,
            diagnostics: McpDiagnostics::default(),
        };
        if let Err(error) = validation {
            status.state = "invalid".into();
            status.detail = error.message;
            if let Some(locations) = &mut status.locations {
                locations.target_source = LocationSource::Invalid;
                locations.review_reason = None;
            }
            return status;
        }
        status.config_path = path.to_string_lossy().into_owned();
        status.items = self.check_items(config.id);
        match self.snapshot(config.id) {
            Ok(snapshot) => {
                status.revision = snapshot.revision;
                match adapters::merge_mcp_config(
                    config.id,
                    &snapshot.effective,
                    &self.server(config.id),
                    false,
                ) {
                    Ok((_, false)) => {
                        status.state = "installed".into();
                        status.config_key = Some(server_key(&self.server(config.id)));
                        let pending = status
                            .items
                            .iter()
                            .find(|item| item.state != McpCheckItemState::Ready);
                        if let Some(pending) = pending {
                            status.detail = pending.detail.clone();
                        } else if snapshot.effective != snapshot.original {
                            status.detail = status.items[0].detail.clone();
                        } else {
                            status.tracks_client = true;
                            status.detail =
                                "The Pivor MCP configuration and files match. Reload the client to apply them".into();
                        }
                    }
                    Ok((_, true)) if detected => {
                        status.state = "ready".into();
                        if status.items.iter().any(|item| {
                            item.id == "legacy_global_dedup"
                                && item.state == McpCheckItemState::Outdated
                        }) {
                            status.detail = "Install the Pivor plugin to back up and remove duplicate pivor entries from the legacy global configuration".into();
                        } else {
                            status.detail = "Pivor MCP is ready to install".into();
                        }
                    }
                    Ok(_) => {}
                    Err(error) => {
                        if error.code == "mcp_conflict"
                            && self.matches_legacy(config.id, &snapshot.effective)
                        {
                            status.state = "installed".into();
                            status.detail = "Configuration is installed. Update the connection to identify which client connects".into();
                            status.config_key = Some(server_key(&self.legacy_server()));
                            return status;
                        }
                        if error.code == "mcp_conflict"
                            && let Some(command) =
                                self.other_command(config.id, &snapshot.effective)
                        {
                            status.state = "different_command".into();
                            status.detail = "Only the MCP executable path differs. The previous path is unverified and stays unchanged when switching services".into();
                            status.other_mcp_command = Some(command);
                            if let Some(item) =
                                status.items.iter_mut().find(|item| item.id == "mcp_config")
                            {
                                item.state = McpCheckItemState::Outdated;
                                item.detail = status.detail.clone();
                            }
                            return status;
                        }
                        status.state = if error.code == "mcp_conflict" {
                            "conflict"
                        } else {
                            "invalid"
                        }
                        .into();
                        status.detail = error.message;
                    }
                }
            }
            Err(error) => {
                status.state = "invalid".into();
                status.detail = error.message;
            }
        }
        status
    }
}
