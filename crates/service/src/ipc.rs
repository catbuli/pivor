use crate::service_log::{io_detail, record as log};
use pivor_core::{ServiceLogLevel, TaskRecord};
use std::{
    fs::{self, DirBuilder},
    io,
    path::{Path, PathBuf},
};

pub fn ipc_dir(data_dir: &Path) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;

        let normalized = fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
        let bucket = normalized
            .as_os_str()
            .as_bytes()
            .iter()
            .fold(0x6c62272e07bb014262b821756295c58d_u128, |hash, byte| {
                (hash ^ u128::from(*byte)).wrapping_mul(0x1000000000000000000013b)
            });
        let uid = unsafe { libc::geteuid() };
        PathBuf::from(format!("/tmp/pivor-ipc-{uid}/{bucket:032x}"))
    }
    #[cfg(not(unix))]
    {
        data_dir.join("ipc")
    }
}

fn prepare_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    prepare_directory(dir.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "IPC directory must have a parent",
        )
    })?)?;
    prepare_directory(dir)
}

fn prepare_directory(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};

    #[cfg(unix)]
    let created = DirBuilder::new().mode(0o700).create(dir);
    #[cfg(not(unix))]
    let created = DirBuilder::new().create(dir);
    match created {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let metadata = fs::symlink_metadata(dir)?;
    if !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            "IPC path must be a directory",
        ));
    }
    #[cfg(unix)]
    {
        if metadata.uid() != unsafe { libc::geteuid() } {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "IPC directory must belong to the current user",
            ));
        }
        if metadata.permissions().mode() & 0o7777 != 0o700 {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

pub fn prepare_task(data_dir: &Path, task_id: &str) -> Option<String> {
    #[cfg(unix)]
    {
        let dir = ipc_dir(data_dir);
        if let Err(error) = prepare_dir(&dir) {
            log(
                ServiceLogLevel::Warn,
                "service/ipc",
                "Could not prepare the private IPC directory",
                Some(io_detail(&error)),
            );
            return None;
        }
        wait_command(&dir, &dir.join(format!("{task_id}.done")))
    }
    #[cfg(not(unix))]
    {
        let _ = (data_dir, task_id);
        None
    }
}

#[cfg(unix)]
fn wait_command(dir: &Path, path: &Path) -> Option<String> {
    let directory = dir.to_str()?.replace('\'', "'\"'\"'");
    let target = path.to_str()?.replace('\'', "'\"'\"'");
    let script = r#"i=0
while [ ! -f "$2" ]; do
    if [ ! -d "$1" ] || [ ! -x "$1" ]; then
        printf "%s\n" "Cannot access Pivor IPC directory. Use task_wait to check task status." >&2
        exit 1
    fi
    if [ "$i" -lt 25 ]; then
        sleep 0.2 || exit 1
        i=$((i + 1))
    else
        sleep 1 || exit 1
    fi
done
cat -- "$2""#;
    Some(format!(
        "sh -c '{script}' pivor-wait '{directory}' '{target}'"
    ))
}

pub fn mark_done(data_dir: &Path, record: &TaskRecord) -> bool {
    let dir = ipc_dir(data_dir);
    if let Err(error) = write_done(&dir, record) {
        log(
            ServiceLogLevel::Error,
            "service/ipc",
            "Could not write the task completion marker",
            Some(format!(
                "{} | {}",
                crate::service_log::task_detail(record),
                io_detail(&error)
            )),
        );
        return false;
    }
    true
}

fn write_done(dir: &Path, record: &TaskRecord) -> io::Result<()> {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    prepare_dir(dir)?;
    let mut payload = serde_json::to_vec(&serde_json::json!({
        "id": record.id,
        "session_id": record.session_id,
        "cli_id": record.cli_id,
        "state": record.state,
        "exit_code": record.exit_code,
        "provider_session_id": record.provider_session_id,
        "output": record.output,
        "output_truncated": record.output_truncated,
        "error": record.error,
    }))
    .map_err(io::Error::other)?;
    payload.push(b'\n');
    let pending = crate::files::stage_file(dir, &payload)?;
    #[cfg(unix)]
    pending
        .as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    pending.as_file().sync_all()?;
    pending
        .persist(dir.join(format!("{}.done", record.id)))
        .map_err(|error| error.error)?;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests;
