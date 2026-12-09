use pivor_core::ApiError;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

mod session;
#[cfg(test)]
mod tests;

pub(crate) use session::SessionWorktree;

pub struct PreparedWorktree {
    pub original_root: PathBuf,
    pub worktree_root: PathBuf,
    pub execution_cwd: PathBuf,
    pub branch: String,
}

fn git(cwd: &Path) -> Command {
    let mut command = Command::new("git");
    command.arg("-C").arg(dunce::simplified(cwd));
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
    ] {
        command.env_remove(key);
    }
    command
}

fn repository_subpath<'a>(cwd: &'a Path, code: &str) -> Result<(PathBuf, &'a Path), ApiError> {
    let repository_error = || {
        ApiError::new(
            code,
            "Could not identify the Git repository for the working directory",
        )
    };
    let output = git(cwd)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .map_err(|error| ApiError::new(code, format!("Could not run Git: {error}")))?;
    if !output.status.success() {
        return Err(repository_error());
    }
    let root = std::str::from_utf8(&output.stdout).map_err(|_| repository_error())?;
    let root = root.strip_suffix('\n').ok_or_else(repository_error)?;
    let root = fs::canonicalize(if cfg!(windows) {
        root.strip_suffix('\r').unwrap_or(root)
    } else {
        root
    })
    .map_err(|_| repository_error())?;
    let relative_subpath = cwd.strip_prefix(&root).map_err(|_| repository_error())?;
    Ok((root, relative_subpath))
}

fn execution_directory(worktree_root: &Path, relative_subpath: &Path) -> Option<PathBuf> {
    let cwd = fs::canonicalize(worktree_root.join(relative_subpath)).ok()?;
    (cwd.starts_with(worktree_root) && cwd.is_dir()).then_some(cwd)
}

pub fn has_commit(cwd: &Path) -> bool {
    repository_subpath(cwd, "invalid_worktree").is_ok()
        && git(cwd)
            .args(["rev-parse", "--verify", "HEAD"])
            .output()
            .is_ok_and(|output| output.status.success())
}

pub fn prepare_worktree(
    data_dir: &Path,
    session_id: &str,
    cwd: &Path,
) -> Result<PreparedWorktree, ApiError> {
    let (repo_root, relative_subpath) = repository_subpath(cwd, "invalid_worktree")?;
    if !git(cwd)
        .args(["rev-parse", "--verify", "HEAD"])
        .output()
        .is_ok_and(|output| output.status.success())
    {
        return Err(ApiError::new(
            "invalid_worktree",
            "The Git repository must have at least one commit",
        ));
    }
    let worktrees_dir = data_dir.join("worktrees");
    fs::create_dir_all(&worktrees_dir).map_err(crate::internal)?;
    if fs::canonicalize(&worktrees_dir).as_deref().ok() != Some(worktrees_dir.as_path()) {
        return Err(ApiError::new(
            "invalid_worktree",
            "The managed worktree directory cannot be a symlink",
        ));
    }
    let worktree_root = worktrees_dir.join(session_id);
    match fs::symlink_metadata(&worktree_root) {
        Ok(_) => {
            return Err(ApiError::new(
                "invalid_worktree",
                "The session worktree path already exists",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(crate::internal(error)),
    }
    let branch = format!("pivor/{}", &session_id[..12]);
    let output = git(&repo_root)
        .args(["worktree", "add", "-b", &branch])
        .arg(dunce::simplified(&worktree_root))
        .arg("HEAD")
        .output()
        .map_err(|error| {
            ApiError::new("invalid_worktree", format!("Could not run Git: {error}"))
        })?;
    if !output.status.success() {
        if worktree_root.is_dir() {
            remove_worktree(data_dir, &worktree_root, cwd);
        }
        return Err(ApiError::new(
            "invalid_worktree",
            format!(
                "Could not create the Git worktree: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        ));
    }
    let Some(execution_cwd) = execution_directory(&worktree_root, relative_subpath) else {
        remove_worktree(data_dir, &worktree_root, cwd);
        return Err(ApiError::new(
            "invalid_worktree",
            "The corresponding working subdirectory is missing from the Git worktree",
        ));
    };
    Ok(PreparedWorktree {
        original_root: repo_root,
        worktree_root,
        execution_cwd,
        branch,
    })
}

pub fn resolve_existing_worktree(
    worktree_path: &str,
    original_cwd: &Path,
) -> Result<(PathBuf, PathBuf), ApiError> {
    let worktree_root = Path::new(worktree_path);
    if !worktree_root.is_dir()
        || fs::canonicalize(worktree_root).as_deref().ok() != Some(worktree_root)
    {
        return Err(ApiError::new(
            "worktree_missing",
            "The session's Git worktree directory is no longer valid",
        ));
    }
    let (original_root, relative_subpath) = repository_subpath(original_cwd, "worktree_missing")?;
    let cwd = execution_directory(worktree_root, relative_subpath).ok_or_else(|| {
        ApiError::new(
            "worktree_missing",
            "The corresponding working subdirectory is missing from the Git worktree",
        )
    })?;
    Ok((cwd, original_root))
}

pub fn discard_worktree(data_dir: &Path, tree: PreparedWorktree, original_cwd: &Path) {
    remove_worktree(data_dir, &tree.worktree_root, original_cwd);
    let _ = git(&tree.original_root)
        .args(["branch", "-D", &tree.branch])
        .output();
}

fn remove_worktree(data_dir: &Path, worktree_path: &Path, original_cwd: &Path) {
    let worktrees_dir = data_dir.join("worktrees");
    if worktree_path.parent() != Some(worktrees_dir.as_path())
        || worktree_path.file_name().is_none()
        || fs::canonicalize(&worktrees_dir).as_deref().ok() != Some(worktrees_dir.as_path())
    {
        return;
    }
    match fs::symlink_metadata(worktree_path) {
        Ok(metadata) if metadata.is_dir() => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        _ => return,
    }
    let removed = git(original_cwd)
        .args(["worktree", "remove", "--force"])
        .arg(dunce::simplified(worktree_path))
        .output()
        .is_ok_and(|output| output.status.success());
    if !removed
        && let Err(error) = fs::remove_dir_all(worktree_path)
        && error.kind() != io::ErrorKind::NotFound
    {
        crate::service_log::record(
            pivor_core::ServiceLogLevel::Warn,
            "service/worktree",
            "Could not remove the Git worktree",
            Some(crate::service_log::io_detail(&error)),
        );
    }
}
