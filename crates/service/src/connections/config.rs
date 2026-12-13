use super::Connections;
use crate::adapters;
use pivor_core::{ApiError, CliId};
use serde_json::Value;
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    io::Write,
    path::{Path, PathBuf},
};

struct FileChange {
    path: PathBuf,
    original: Option<Vec<u8>>,
    updated: Option<Vec<u8>>,
    pending: Option<tempfile::NamedTempFile>,
    restore: Option<tempfile::NamedTempFile>,
}

#[derive(Default)]
pub(super) struct Installation {
    changes: Vec<FileChange>,
    applied: usize,
    pub(super) backup_path: Option<String>,
}

fn config_changed() -> ApiError {
    ApiError::new(
        "config_changed",
        "The connection files changed. Rescan before installing",
    )
}

impl Installation {
    pub(super) fn prepare(
        &mut self,
        path: PathBuf,
        original: Option<Vec<u8>>,
        updated: Option<Vec<u8>>,
        backup: bool,
    ) -> Result<(), ApiError> {
        if original == updated {
            return Ok(());
        }
        let pending = updated
            .as_ref()
            .map(|bytes| prepare_atomic_file(&path, bytes))
            .transpose()?;
        let restore = original
            .as_ref()
            .map(|bytes| prepare_atomic_file(&path, bytes))
            .transpose()?;
        if backup && let Some(bytes) = &original {
            let backup = backup_file(&path, bytes)?;
            self.backup_path.get_or_insert(backup);
        }
        self.changes.push(FileChange {
            path,
            original,
            updated,
            pending,
            restore,
        });
        Ok(())
    }

    pub(super) fn changed(&self) -> bool {
        !self.changes.is_empty()
    }

    pub(super) fn finish(mut self) -> Option<String> {
        for change in &mut self.changes {
            change.restore.take();
            if change.updated.is_none()
                && let Some(parent) = change.path.parent()
            {
                let _ = std::fs::remove_dir(parent);
            }
        }
        self.backup_path
    }

    pub(super) fn commit<T>(
        &mut self,
        verify: impl FnOnce() -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let result = (|| {
            for change in &self.changes {
                if read_existing_file(&change.path)? != change.original {
                    return Err(config_changed());
                }
            }
            for change in &mut self.changes {
                if read_existing_file(&change.path)? != change.original {
                    return Err(config_changed());
                }
                if let Some(pending) = change.pending.take() {
                    pending.persist(&change.path).map_err(crate::internal)?;
                } else {
                    std::fs::remove_file(&change.path).map_err(crate::internal)?;
                }
                self.applied += 1;
            }
            verify()
        })();
        match result {
            Ok(value) => Ok(value),
            Err(error) => {
                let mut failed = Vec::new();
                for change in self.changes[..self.applied].iter_mut().rev() {
                    let restored = (|| {
                        if read_existing_file(&change.path)? != change.updated {
                            return Err(config_changed());
                        }
                        if let Some(restore) = change.restore.take() {
                            if let Err(error) = restore.persist(&change.path) {
                                change.restore = Some(error.file);
                                return Err(crate::internal(error.error));
                            }
                        } else {
                            std::fs::remove_file(&change.path).map_err(crate::internal)?;
                        }
                        Ok(())
                    })();
                    if restored.is_err() {
                        let mut detail = change.path.display().to_string();
                        if let Some(restore) = change.restore.take() {
                            match restore.keep() {
                                Ok((_, path)) => detail
                                    .push_str(&format!(" (recovery copy: {})", path.display())),
                                Err(error) => detail.push_str(&format!(
                                    " (could not preserve recovery copy: {})",
                                    error.error
                                )),
                            }
                        }
                        failed.push(detail);
                    }
                }
                if failed.is_empty() {
                    Err(error)
                } else {
                    Err(ApiError::new(
                        "install_rollback_failed",
                        format!(
                            "Installation failed ({}). Could not restore these externally changed or inaccessible files: {}. Check the preserved backups before retrying",
                            error.code,
                            failed.join(", ")
                        ),
                    ))
                }
            }
        }
    }
}

pub(super) struct ConfigSnapshot {
    pub(super) original: Vec<u8>,
    pub(super) effective: Vec<u8>,
    pub(super) plugin_files: Vec<(adapters::PluginFile, Option<Vec<u8>>)>,
    pub(super) revision: String,
}

pub(super) struct ConfigContents {
    pub(super) original: Option<Vec<u8>>,
    pub(super) effective: Vec<u8>,
    pub(super) shared: Vec<u8>,
}

impl Connections {
    pub(super) fn load_config(&self, id: CliId) -> Result<ConfigContents, ApiError> {
        let original = read_existing_file(&self.path(id))?;
        let (effective, shared) = adapters::load_mcp_config(
            id,
            original.as_deref().unwrap_or_default(),
            &self.home,
            read_config,
        )?;
        Ok(ConfigContents {
            original,
            effective,
            shared,
        })
    }

    pub(super) fn snapshot(&self, id: CliId) -> Result<ConfigSnapshot, ApiError> {
        let target = &self.targets[&id];
        target.validate(self.environment.isolated_home.as_deref())?;
        let ConfigContents {
            original,
            effective,
            shared,
        } = self.load_config(id)?;
        let mut digest = DefaultHasher::new();
        id.hash(&mut digest);
        self.executable.hash(&mut digest);
        self.data_dir.hash(&mut digest);
        target.path.as_os_str().hash(&mut digest);
        target.locations.hash(&mut digest);
        if self.environment.isolated_home.is_none() {
            self.environment
                .directories(id)
                .execution
                .as_deref()
                .map(Path::as_os_str)
                .hash(&mut digest);
        }
        original.hash(&mut digest);
        shared.hash(&mut digest);
        let mut plugin_files = Vec::new();
        for file in &target.plugins {
            let current = read_existing_file(&file.path)?;
            file.path.hash(&mut digest);
            file.contents.hash(&mut digest);
            current.hash(&mut digest);
            plugin_files.push((file.clone(), current));
        }
        for obsolete in &target.obsolete {
            if obsolete.symlink_metadata().is_ok() {
                let bytes = read_config(obsolete)?;
                obsolete.hash(&mut digest);
                bytes.hash(&mut digest);
            }
        }
        for legacy in &target.legacy {
            if let Ok(bytes) = read_config(legacy) {
                legacy.hash(&mut digest);
                bytes.hash(&mut digest);
            }
        }
        Ok(ConfigSnapshot {
            original: original.unwrap_or_default(),
            effective,
            plugin_files,
            revision: format_revision(digest),
        })
    }
}

pub(super) fn backup_file(path: &Path, original: &[u8]) -> Result<String, ApiError> {
    let parent = path
        .parent()
        .ok_or_else(|| ApiError::new("invalid_config", "Invalid configuration directory"))?;
    let backup = parent.join(format!(
        "{}.pivor-{}.bak",
        path.file_name().unwrap().to_string_lossy(),
        uuid::Uuid::new_v4()
    ));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&backup)
        .map_err(crate::internal)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(crate::internal)?;
    }
    file.write_all(original).map_err(crate::internal)?;
    file.sync_all().map_err(crate::internal)?;
    Ok(backup.to_string_lossy().into_owned())
}

pub(super) fn prepare_atomic_file(
    path: &Path,
    bytes: &[u8],
) -> Result<tempfile::NamedTempFile, ApiError> {
    let parent = path
        .parent()
        .ok_or_else(|| ApiError::new("invalid_config", "Invalid configuration directory"))?;
    std::fs::create_dir_all(parent).map_err(crate::internal)?;
    let pending = crate::files::stage_file(parent, bytes).map_err(crate::internal)?;
    pending.as_file().sync_all().map_err(crate::internal)?;
    Ok(pending)
}

pub(crate) fn server_key(server: &Value) -> String {
    let mut digest = DefaultHasher::new();
    serde_json::to_vec(server)
        .unwrap()
        .as_slice()
        .hash(&mut digest);
    format_revision(digest)
}

pub(super) fn read_config(path: &Path) -> Result<Vec<u8>, ApiError> {
    Ok(read_existing_file(path)?.unwrap_or_default())
}

pub(super) fn read_existing_file(path: &Path) -> Result<Option<Vec<u8>>, ApiError> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.is_file() => {
            return Err(ApiError::new(
                "invalid_config",
                "The configuration must be a regular file. Check the path",
            ));
        }
        Ok(metadata) if metadata.len() > 4 * 1024 * 1024 => {
            return Err(ApiError::new(
                "invalid_config",
                "The configuration file exceeds 4 MiB. Edit it manually",
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(crate::internal(error)),
        _ => {}
    }
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(crate::internal(error)),
    }
}

fn format_revision(digest: DefaultHasher) -> String {
    format!("{:016x}", digest.finish())
}

#[cfg(test)]
mod tests;
