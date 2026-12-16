use crate::{
    diff::{Numstat, parse_numstat},
    git::{Git, append_output, complete_fields},
    worktree::{self, SessionWorktree},
};
use pivor_core::{
    ApiError, HandoffHistoryScope, HandoffTaskRequest, HandoffWorkspace, TaskHandoff, TaskKind,
    TaskRecord, TaskState,
};
use serde_json::{Value, json};
use std::path::Path;

const MAX_SOURCE_PROMPT: usize = 4 * 1024;
const MAX_SOURCE_OUTPUT: usize = 8 * 1024;
const MAX_PATHS: usize = 32;
const MAX_PATH_BYTES: usize = 8 * 1024;
const PATH_BUFFER_LIMIT: usize = MAX_PATH_BYTES + MAX_PATHS + 1;

mod context;
mod render;
pub(crate) mod summary;

use super::TaskManager;
pub(super) use context::{PreparedHandoffContext, prepare_context};
#[cfg(test)]
pub(super) use render::legacy_reference;
pub(super) use render::render;

impl super::TaskManager {
    pub(super) async fn handoff_source(&self, id: &str) -> Result<TaskRecord, ApiError> {
        self.task_of_kind(id, Some(TaskKind::Standard)).await?;
        let (task, pending) = self.0.store.latest_turn_for_task(id.to_owned()).await?;
        if !task.state.is_terminal() {
            return Err(ApiError::new(
                "session_busy",
                "Wait for the source session to finish before handing it off",
            ));
        }
        if task.id != id {
            return Err(ApiError::new(
                "session_advanced",
                format!(
                    "The source session has newer turns. Use the latest task ID: {}",
                    task.id
                ),
            ));
        }
        if pending
            || (task.state == TaskState::Interrupted
                && crate::adapters::unconfirmed_execution(task.cli_id).is_some())
        {
            return Err(ApiError::new(
                "session_outcome_unknown",
                "The previous execution may still be running. Confirm it has stopped before starting a new task",
            ));
        }
        Ok(task)
    }
}

pub(super) fn details(
    source: &TaskRecord,
    request: &HandoffTaskRequest,
) -> Result<TaskHandoff, ApiError> {
    let workspace = request.workspace.unwrap_or_default();
    let include_changes = request.include_changes.unwrap_or_default();
    let include_diff_stats = request.include_diff_stats.unwrap_or_default();
    let history_scope = request.history_scope.unwrap_or_default();
    let include_prompt = request.include_prompt.unwrap_or_default();
    let include_output = request.include_output.unwrap_or_default();
    let include_steps = request.include_steps.unwrap_or_default();
    if include_diff_stats && !include_changes {
        return Err(ApiError::new(
            "invalid_request",
            "include_diff_stats requires include_changes",
        ));
    }
    if workspace == HandoffWorkspace::Original && include_changes {
        return Err(ApiError::new(
            "invalid_request",
            "include_changes requires workspace: source. Omit it when switching to the original directory",
        ));
    }
    if history_scope != HandoffHistoryScope::Turn
        && !(include_prompt || include_output || include_steps)
    {
        return Err(ApiError::new(
            "invalid_request",
            "Session or chain history requires include_prompt, include_output or include_steps",
        ));
    }
    let shares_worktree = workspace == HandoffWorkspace::Source && source.worktree_path.is_some();
    Ok(TaskHandoff {
        source_task_id: source.id.clone(),
        source_session_id: source.session_id.clone(),
        source_cli_id: source.cli_id,
        source_agent_id: source.agent_id.clone(),
        source_agent_name: source.agent_name.clone(),
        workspace,
        include_prompt,
        include_output,
        include_changes,
        history_scope,
        include_steps,
        include_diff_stats,
        summary_task_id: None,
        summary_status: None,
        summary_reason: None,
        worktree_owner_session_id: shares_worktree.then(|| {
            source
                .borrowed_worktree_owner()
                .unwrap_or(&source.session_id)
                .to_owned()
        }),
    })
}

fn source_context(source: &TaskRecord, info: &TaskHandoff) -> Option<Value> {
    if !info.include_prompt && !info.include_output {
        return None;
    }
    let mut data = json!({"source_state": source.state});
    if info.include_prompt {
        let end = source.prompt.floor_char_boundary(MAX_SOURCE_PROMPT);
        data["source_prompt"] = json!(&source.prompt[..end]);
        data["prompt_truncated"] = json!(end < source.prompt.len());
    }
    if info.include_output {
        let end = source.output.floor_char_boundary(MAX_SOURCE_OUTPUT);
        data["source_output"] = json!(&source.output[..end]);
        data["output_truncated"] = json!(source.output_truncated || end < source.output.len());
    }
    Some(data)
}

pub(super) fn prepare_execution(
    data_dir: &Path,
    record: &TaskRecord,
    cwd: &Path,
) -> Result<Option<WorkspaceChanges>, ApiError> {
    let original = Path::new(&record.cwd);
    if !original.is_dir() || original.canonicalize().as_deref().ok() != Some(original) {
        return Err(ApiError::new(
            "invalid_workspace",
            "The original working directory changed while waiting",
        ));
    }
    if let Some(path) = &record.worktree_path {
        SessionWorktree::open(data_dir, record)?.check_branch()?;
        if worktree::resolve_existing_worktree(path, original)?.0 != cwd {
            return Err(ApiError::new(
                "worktree_changed",
                "The worktree directory changed while waiting",
            ));
        }
    }
    record
        .handoff
        .as_ref()
        .filter(|info| record.parent_task_id.is_none() && info.include_changes)
        .map(|info| changes(cwd, record.worktree_path.is_some(), info.include_diff_stats))
        .transpose()
}

struct ChangedPath {
    name: String,
    stats: Option<Numstat>,
}

pub(super) struct WorkspaceChanges {
    base: String,
    head: String,
    paths: Vec<ChangedPath>,
    truncated: bool,
    include_stats: bool,
}

impl WorkspaceChanges {
    fn value(&self) -> Value {
        let mut value = json!({
            "base": self.base,
            "head": self.head,
            "paths_relative_to_cwd": self.paths.iter().map(|path| &path.name).collect::<Vec<_>>(),
            "truncated": self.truncated,
        });
        if self.include_stats {
            value["diff_stats"] = Value::Array(
                self.paths
                    .iter()
                    .filter_map(|path| {
                        Some(match path.stats? {
                            Numstat::Text {
                                additions,
                                deletions,
                            } => json!({
                                "path": path.name,
                                "additions": additions,
                                "deletions": deletions,
                            }),
                            Numstat::Binary => json!({"path": path.name, "binary": true}),
                        })
                    })
                    .collect(),
            );
        }
        value
    }

    fn omit_last_path(&mut self) -> bool {
        self.truncated = true;
        self.paths.pop().is_some()
    }
}

fn changes(
    cwd: &Path,
    shared_worktree: bool,
    include_stats: bool,
) -> Result<WorkspaceChanges, ApiError> {
    let unavailable = || {
        ApiError::new(
            "handoff_changes_unavailable",
            "Could not collect the Git baseline and changed paths. Check the repository or retry without include_changes",
        )
    };
    let mut git = Git::new(cwd);
    git.disable_filters().map_err(|_| unavailable())?;
    let head = git
        .reference(["rev-parse", "--verify", "HEAD"])
        .ok_or_else(unavailable)?;
    let base = if shared_worktree {
        git.reference(["merge-base", &head, "main-worktree/HEAD"])
            .ok_or_else(unavailable)?
    } else {
        head.clone()
    };
    let mut tracked = Vec::new();
    append_output(
        git.command().args([
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--relative",
            if include_stats {
                "--numstat"
            } else {
                "--name-only"
            },
            "-z",
            &base,
            "--",
            ".",
        ]),
        false,
        &mut tracked,
        PATH_BUFFER_LIMIT,
    )
    .map_err(|_| unavailable())?;
    let mut untracked = Vec::new();
    append_output(
        git.command().args([
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            ".",
        ]),
        false,
        &mut untracked,
        PATH_BUFFER_LIMIT,
    )
    .map_err(|_| unavailable())?;
    let mut paths = Vec::new();
    let mut bytes = 0;
    let mut truncated = tracked.len() == PATH_BUFFER_LIMIT || untracked.len() == PATH_BUFFER_LIMIT;
    let tracked = complete_fields(&tracked).filter_map(|entry| {
        if include_stats {
            parse_numstat(entry).map(|(path, stats)| (path, Some(stats)))
        } else {
            Some((entry, None))
        }
    });
    for (path, stats) in tracked.chain(complete_fields(&untracked).map(|path| (path, None))) {
        let path = String::from_utf8_lossy(path);
        bytes += path.len();
        if paths.len() == MAX_PATHS || bytes > MAX_PATH_BYTES {
            truncated = true;
            break;
        }
        paths.push(ChangedPath {
            name: path.into_owned(),
            stats,
        });
    }
    let mut changes = WorkspaceChanges {
        base,
        head,
        paths,
        truncated,
        include_stats,
    };
    if include_stats {
        while render::escaped_json(&changes.value()).len() > MAX_PATH_BYTES
            && changes.omit_last_path()
        {}
    }
    Ok(changes)
}
