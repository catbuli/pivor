use crate::{
    ApiResult, AppState,
    git::{Git, check_status, fields, os_string, output, strip_newline},
};
use axum::{
    Json,
    extract::{Path as RoutePath, State},
};
use pivor_core::{MAX_OUTPUT_BYTES, TaskDiffFile, TaskDiffSummary, TaskRecord};
use std::{
    collections::HashMap,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const DIFF_OPTIONS: [&str; 7] = [
    "diff",
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "--no-renames",
    "--ignore-submodules=dirty",
    "--no-relative",
];

pub(super) async fn task_diff(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
) -> ApiResult<TaskDiffSummary> {
    let task = state.manager.task(&id).await?;
    let summary = crate::service_log::spawn_blocking(move || collect_task_diff(&task))
        .await
        .map_err(crate::internal)?;
    Ok(Json(summary))
}

pub fn collect_task_diff(task: &TaskRecord) -> TaskDiffSummary {
    let worktree = task.worktree_path.as_deref().map(Path::new);
    let cwd = worktree.unwrap_or_else(|| Path::new(&task.cwd));
    if worktree.is_some() && !cwd.is_dir() {
        return unavailable("The task's Git worktree was removed or is unavailable");
    }
    let root = match Git::new(cwd).output(["rev-parse", "--show-toplevel"]) {
        Ok(root) => PathBuf::from(os_string(strip_newline(&root))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return unavailable("The working directory is missing or Git is unavailable");
        }
        Err(_) => {
            return unavailable(
                "The task working directory is not in an accessible Git repository",
            );
        }
    };
    if let Some(worktree) = worktree
        && (root.canonicalize().ok().as_deref() != Some(worktree)
            || !worktree.join(".git").is_file())
    {
        return unavailable("The task's Git worktree was removed or is unavailable");
    }
    read_summary(Git::new(&root), worktree.is_some()).unwrap_or_else(|_| {
        unavailable("Could not read Git changes. Check the working directory and try again")
    })
}

fn unavailable(detail: &str) -> TaskDiffSummary {
    TaskDiffSummary {
        available: false,
        detail: Some(detail.into()),
        branch: None,
        files: Vec::new(),
        diff: String::new(),
        truncated: false,
    }
}

fn read_summary(mut git: Git<'_>, worktree: bool) -> io::Result<TaskDiffSummary> {
    git.disable_filters()?;
    let branch = git.reference(["symbolic-ref", "--quiet", "--short", "HEAD"]);
    let head = git.reference(["rev-parse", "--verify", "HEAD"]);
    let mut detail =
        (!worktree).then_some("Showing changes in the current workspace relative to HEAD");
    let mut base = if let Some(head) = &head {
        head.clone()
    } else {
        detail = Some("The repository has no commits. Showing changes relative to an empty tree");
        String::from_utf8_lossy(strip_newline(&git.output([
            "hash-object",
            "-t",
            "tree",
            "--stdin",
        ])?))
        .into_owned()
    };
    let untracked = git.output(["ls-files", "--others", "--exclude-standard", "-z", "--"])?;
    let mut statuses = git.tracked("--name-status", &base)?;
    if worktree
        && statuses.is_empty()
        && untracked.is_empty()
        && let Some(merge_base) = git.reference(["merge-base", "HEAD", "main-worktree/HEAD"])
        && merge_base != base
    {
        base = merge_base;
        statuses = git.tracked("--name-status", &base)?;
        detail = Some(
            "The worktree is clean. Showing committed changes relative to its common ancestor with the main workspace",
        );
    }

    let mut files = Vec::new();
    let mut patch = Vec::new();
    if !statuses.is_empty() {
        let stats = git.tracked("--numstat", &base)?;
        let stats: HashMap<_, _> = fields(&stats).filter_map(parse_numstat).collect();
        let mut entries = fields(&statuses);
        while let Some((status, path)) = entries.next().zip(entries.next()) {
            let (additions, deletions) = stats.get(path).copied().unwrap_or_default();
            files.push(diff_file(path, status, additions, deletions));
        }
        git.append_patch(
            git.command()
                .args(DIFF_OPTIONS)
                .args(["--patch", &base, "--"]),
            false,
            &mut patch,
        )?;
    }
    for path in fields(&untracked) {
        let name = os_string(path);
        let mut counts = (0, 0);
        if !path.ends_with(b"/") {
            let mut args = git.command();
            args.args(DIFF_OPTIONS)
                .args(["--no-index", "--numstat", "--", "/dev/null"])
                .arg(&name);
            let stats = output(&mut args, true)?;
            if let Some((_, lines)) = parse_numstat(&stats) {
                counts = lines;
            }
            if patch.len() <= MAX_OUTPUT_BYTES {
                git.append_patch(
                    git.command()
                        .args(DIFF_OPTIONS)
                        .args(["--no-index", "--patch", "--", "/dev/null"])
                        .arg(&name),
                    true,
                    &mut patch,
                )?;
            }
        }
        files.push(diff_file(path, b"?", counts.0, counts.1));
    }
    let mut diff = String::from_utf8_lossy(&patch).into_owned();
    let truncated = diff.len() > MAX_OUTPUT_BYTES;
    diff.truncate(diff.floor_char_boundary(MAX_OUTPUT_BYTES));
    Ok(TaskDiffSummary {
        available: true,
        detail: detail.map(str::to_owned),
        branch,
        files,
        diff,
        truncated,
    })
}

impl Git<'_> {
    fn tracked(&self, format: &str, base: &str) -> io::Result<Vec<u8>> {
        output(
            self.command()
                .args(DIFF_OPTIONS)
                .args([format, "-z", base, "--"]),
            false,
        )
    }

    fn append_patch(
        &self,
        command: &mut Command,
        allow_difference: bool,
        patch: &mut Vec<u8>,
    ) -> io::Result<()> {
        let mut child = command.stdout(Stdio::piped()).spawn()?;
        let mut stdout = child.stdout.take().unwrap();
        let remaining = MAX_OUTPUT_BYTES + 1 - patch.len();
        let result = stdout
            .by_ref()
            .take(remaining as u64)
            .read_to_end(patch)
            .and_then(|_| io::copy(&mut stdout, &mut io::sink()));
        drop(stdout);
        check_status(child.wait()?, allow_difference)?;
        result?;
        Ok(())
    }
}

fn parse_numstat(line: &[u8]) -> Option<(&[u8], (u32, u32))> {
    let mut columns = line.splitn(3, |byte| *byte == b'\t');
    let count = |value| std::str::from_utf8(value).ok()?.parse::<u32>().ok();
    let additions = count(columns.next()?).unwrap_or_default();
    let deletions = count(columns.next()?).unwrap_or_default();
    Some((columns.next()?, (additions, deletions)))
}

fn diff_file(path: &[u8], status: &[u8], additions: u32, deletions: u32) -> TaskDiffFile {
    TaskDiffFile {
        path: String::from_utf8_lossy(path).into_owned(),
        status: String::from_utf8_lossy(status).into_owned(),
        additions,
        deletions,
    }
}

#[cfg(test)]
mod tests;
