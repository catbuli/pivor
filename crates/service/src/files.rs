use pivor_core::ServiceLogLevel;
use std::{
    fs,
    io::{self, Write},
    path::Path,
};
use tempfile::{NamedTempFile, TempPath};

#[derive(Clone, Copy)]
pub(crate) enum RuntimeFileKind {
    OutputSchema,
    ConfigurationPatch,
    ZcodeProviderConfig,
}

impl RuntimeFileKind {
    fn name_parts(self) -> (&'static str, &'static str) {
        match self {
            Self::OutputSchema => (".pivor-output-schema-", ".json"),
            Self::ConfigurationPatch => (".pivor-deepseek-", ".patch.yml"),
            Self::ZcodeProviderConfig => (".pivor-zcode-", ".provider.json"),
        }
    }

    pub(crate) fn write(self, directory: &Path, contents: &[u8]) -> io::Result<TempPath> {
        let (prefix, suffix) = self.name_parts();
        let mut builder = tempfile::Builder::new();
        builder.prefix(prefix).suffix(suffix);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o600));
        }
        let mut file = builder.tempfile_in(directory)?;
        file.write_all(contents)?;
        Ok(file.into_temp_path())
    }
}

pub(crate) fn clear_runtime_files(directory: &Path) {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            log_runtime_cleanup_error(directory, &error);
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                log_runtime_cleanup_error(directory, &error);
                continue;
            }
        };
        if !entry.file_name().to_str().is_some_and(|name| {
            [
                RuntimeFileKind::OutputSchema,
                RuntimeFileKind::ConfigurationPatch,
                RuntimeFileKind::ZcodeProviderConfig,
            ]
            .iter()
            .any(|kind| {
                let (prefix, suffix) = kind.name_parts();
                name.starts_with(prefix) && name.ends_with(suffix)
            })
        }) {
            continue;
        }
        let path = entry.path();
        let result = entry.file_type().and_then(|kind| {
            if kind.is_file() {
                fs::remove_file(&path)
            } else {
                Ok(())
            }
        });
        if let Err(error) = result
            && error.kind() != io::ErrorKind::NotFound
        {
            log_runtime_cleanup_error(&path, &error);
        }
    }
}

fn log_runtime_cleanup_error(path: &Path, error: &io::Error) {
    crate::service_log::record(
        ServiceLogLevel::Warn,
        "service/storage",
        "Could not remove leftover CLI runtime files",
        Some(format!(
            "{} | {}",
            path.display(),
            crate::service_log::io_detail(error)
        )),
    );
}

pub(crate) fn stage_file(directory: &Path, contents: &[u8]) -> io::Result<NamedTempFile> {
    let mut pending = NamedTempFile::new_in(directory)?;
    pending.write_all(contents)?;
    Ok(pending)
}
