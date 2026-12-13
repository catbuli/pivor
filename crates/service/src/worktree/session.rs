use crate::git::{Git, os_string, strip_newline};
use pivor_core::{ApiError, CleanupWorktreeRequest, SessionWorktreeStatus, TaskRecord};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub(crate) struct SessionWorktree<'a> {
    path: &'a Path,
    main: PathBuf,
    branch: Option<&'a str>,
    exists: bool,
    borrowed: bool,
}

impl<'a> SessionWorktree<'a> {
    pub fn open(data_dir: &Path, task: &'a TaskRecord) -> Result<Self, ApiError> {
        let path = task
            .worktree_path
            .as_deref()
            .map(Path::new)
            .ok_or_else(|| {
                ApiError::new("worktree_not_found", "This session has no managed worktree")
            })?;
        let owner = task.borrowed_worktree_owner();
        let exists = managed_path_exists(data_dir, path, owner.unwrap_or(&task.session_id))?;
        let repository = Git::new(Path::new(&task.cwd));
        let listing = repository
            .output(["worktree", "list", "--porcelain", "-z"])
            .map_err(|_| repository_unavailable())?;
        let mut paths = listing
            .split(|byte| *byte == 0)
            .filter_map(|field| field.strip_prefix(b"worktree "))
            .map(|field| PathBuf::from(os_string(field)));
        let main = paths
            .next()
            .and_then(|root| root.canonicalize().ok())
            .ok_or_else(repository_unavailable)?;
        if exists {
            let registered = paths.any(|entry| {
                entry == path || entry.canonicalize().is_ok_and(|entry| entry == path)
            });
            let git_file = path.join(".git");
            if !registered || !fs::symlink_metadata(git_file).is_ok_and(|meta| meta.is_file()) {
                return Err(ApiError::new(
                    "invalid_worktree",
                    "This directory is not a registered worktree of the repository",
                ));
            }
            let common_dir = git_path(&repository, "--git-common-dir")?;
            let linked = Git::new(path);
            if git_path(&linked, "--git-common-dir")? != common_dir
                || git_path(&linked, "--show-toplevel")? != path
            {
                return Err(ApiError::new(
                    "invalid_worktree",
                    "The worktree's Git repository or root directory has changed",
                ));
            }
        }
        Ok(Self {
            path,
            main,
            branch: task.worktree_branch.as_deref(),
            exists,
            borrowed: owner.is_some(),
        })
    }

    pub fn check_branch(&self) -> Result<(), ApiError> {
        if !self.exists {
            return Err(ApiError::new(
                "worktree_missing",
                "The shared Git worktree is missing",
            ));
        }
        let current = Git::new(self.path).reference(["symbolic-ref", "--quiet", "HEAD"]);
        if current.is_none() || current != self.branch.map(|branch| format!("refs/heads/{branch}"))
        {
            return Err(ApiError::new(
                "worktree_changed",
                "The shared worktree is no longer on the original branch",
            ));
        }
        Ok(())
    }

    pub fn status(&self, active: bool) -> Result<SessionWorktreeStatus, ApiError> {
        let main = Git::new(&self.main);
        let head = main.reference(["rev-parse", "--verify", "HEAD"]);
        let main_branch = main.reference(["symbolic-ref", "--quiet", "--short", "HEAD"]);
        let main_head = match (&main_branch, &head) {
            (Some(branch), Some(_)) => branch.clone(),
            (Some(branch), None) => format!("{branch} (no commits)"),
            (None, Some(head)) => {
                let short: String = head.chars().take(12).collect();
                format!("HEAD {short} (detached)")
            }
            (None, None) => "HEAD unavailable".into(),
        };
        let branch_ref = self.branch.map(|branch| format!("refs/heads/{branch}"));
        let branch_tip = if let Some(reference) = branch_ref.as_deref() {
            let found = main
                .command()
                .args(["show-ref", "--verify", "--quiet", reference])
                .output()
                .map_err(crate::internal)?;
            match found.status.code() {
                Some(0) => Some(
                    main.reference(["rev-parse", "--verify", reference])
                        .ok_or_else(repository_unavailable)?,
                ),
                Some(1) => None,
                _ => return Err(repository_unavailable()),
            }
        } else {
            None
        };
        let ahead_commits = head
            .as_ref()
            .zip(branch_tip.as_ref())
            .map(|(head, tip)| {
                main.reference(["rev-list", "--count", &format!("{head}..{tip}"), "--"])
                    .and_then(|count| count.parse().ok())
                    .ok_or_else(repository_unavailable)
            })
            .transpose()?;
        let mut uncommitted_changes = false;
        let mut cleanup_blocked = if self.borrowed {
            Some("Only the original session can clean up this shared worktree".into())
        } else {
            active.then(|| "Wait for all tasks using this worktree to finish".into())
        };
        if self.exists {
            let mut linked = Git::new(self.path);
            linked
                .disable_filters()
                .map_err(|_| repository_unavailable())?;
            uncommitted_changes = !linked
                .output([
                    "status",
                    "--porcelain=v1",
                    "-z",
                    "--untracked-files=all",
                    "--ignore-submodules=none",
                ])
                .map_err(|_| repository_unavailable())?
                .is_empty();
            let current_ref = linked.reference(["symbolic-ref", "--quiet", "HEAD"]);
            if cleanup_blocked.is_none() && (current_ref.is_none() || current_ref != branch_ref) {
                cleanup_blocked = Some("The worktree switched branches or has a detached HEAD. Switch back to the original branch first".into());
            }
        }
        let managed_branch = self
            .branch
            .is_some_and(|branch| branch.starts_with("pivor/"));
        let merge_command = branch_ref
            .filter(|reference| {
                managed_branch
                    && main_branch.is_some()
                    && ahead_commits.is_some_and(|count| count > 0)
                    && reference
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"/-._".contains(&byte))
            })
            .map(|reference| format!("git merge -- {reference}"));
        let merge_hint = match (ahead_commits, uncommitted_changes, merge_command.is_some()) {
            (None, _, _) if branch_tip.is_none() => {
                Some("The session branch is missing or was never recorded")
            }
            (None, _, _) => Some("The main repository has no HEAD to compare"),
            (Some(0), true, _) => {
                Some("Commit your changes in the worktree, then refresh to get the merge command")
            }
            (Some(1..), true, true) => Some(
                "The merge includes only committed changes. Commit the worktree changes you want to keep first",
            ),
            (Some(1..), _, false) if main_branch.is_none() => {
                Some("Switch the main repository to the branch that should receive the changes")
            }
            _ => None,
        };
        Ok(SessionWorktreeStatus {
            exists: self.exists,
            branch: self.branch.map(str::to_owned),
            main_cwd: self.main.to_string_lossy().into_owned(),
            main_head,
            uncommitted_changes,
            ahead_commits,
            merge_command,
            merge_hint: merge_hint.map(str::to_owned),
            cleanup_blocked,
            can_delete_branch: !self.borrowed && managed_branch && ahead_commits.is_some(),
        })
    }

    pub fn cleanup(&self, request: CleanupWorktreeRequest) -> Result<(), ApiError> {
        if self.borrowed {
            return Err(ApiError::new(
                "worktree_not_owner",
                "Only the original session can clean up this shared worktree",
            ));
        }
        let force = request.force.unwrap_or_default();
        let delete_branch = request.delete_branch.unwrap_or_default();
        if delete_branch
            && !self
                .branch
                .is_some_and(|branch| branch.starts_with("pivor/"))
        {
            return Err(ApiError::new(
                "invalid_worktree_branch",
                "Only session branches under pivor/ can be deleted",
            ));
        }
        let status = self.status(false)?;
        if let Some(reason) = status.cleanup_blocked {
            return Err(ApiError::new("invalid_worktree", reason));
        }
        if status.uncommitted_changes && !force {
            return Err(ApiError::new(
                "worktree_dirty",
                "The worktree has uncommitted changes. Confirm to force cleanup",
            ));
        }
        let main = Git::new(&self.main);
        let mut delete_flag = "-d";
        if delete_branch {
            match status.ahead_commits {
                Some(0) => {}
                Some(_) if force => delete_flag = "-D",
                Some(_) => {
                    return Err(ApiError::new(
                        "worktree_unmerged",
                        "The session branch has unmerged commits. Confirm to force deletion",
                    ));
                }
                None if main.reference(["rev-parse", "--verify", "HEAD"]).is_none() => {
                    return Err(repository_unavailable());
                }
                None => {}
            }
        }
        if self.exists {
            let mut command = main.command();
            command.args(["worktree", "remove"]);
            if force {
                command.arg("--force");
            }
            run_cleanup(
                command.arg("--").arg(dunce::simplified(self.path)),
                "Could not remove the worktree",
            )?;
        }
        if let Some(branch) = self
            .branch
            .filter(|_| delete_branch && status.can_delete_branch)
        {
            run_cleanup(
                main.command().args(["branch", delete_flag, "--", branch]),
                "The worktree was removed, but the branch could not be deleted",
            )?;
        }
        Ok(())
    }
}

fn managed_path_exists(data_dir: &Path, path: &Path, session_id: &str) -> Result<bool, ApiError> {
    let root = data_dir.join("worktrees");
    let invalid = || {
        ApiError::new(
            "invalid_worktree",
            "The worktree must be inside the managed session directory and cannot be a symlink",
        )
    };
    if path.parent() != Some(root.as_path())
        || path.file_name().and_then(|name| name.to_str()) != Some(session_id)
    {
        return Err(invalid());
    }
    for entry in [&root, path] {
        match fs::symlink_metadata(entry) {
            Ok(metadata)
                if metadata.is_dir() && entry.canonicalize().as_deref().ok() == Some(entry) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Ok(_) => return Err(invalid()),
            Err(error) => return Err(crate::internal(error)),
        }
    }
    Ok(true)
}

fn git_path(git: &Git<'_>, option: &str) -> Result<PathBuf, ApiError> {
    let output = git
        .output(["rev-parse", "--path-format=absolute", option])
        .map_err(|_| repository_unavailable())?;
    PathBuf::from(os_string(strip_newline(&output)))
        .canonicalize()
        .map_err(|_| repository_unavailable())
}

fn repository_unavailable() -> ApiError {
    ApiError::new(
        "worktree_git_unavailable",
        "Could not read the Git status of the worktree or main repository",
    )
}

fn run_cleanup(command: &mut Command, message: &str) -> Result<(), ApiError> {
    let output = command
        .stderr(Stdio::piped())
        .output()
        .map_err(crate::internal)?;
    if !output.status.success() {
        return Err(ApiError::new(
            "worktree_cleanup_failed",
            format!(
                "{message}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        ));
    }
    Ok(())
}
