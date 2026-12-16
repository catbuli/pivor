use crate::{
    git::{Git, append_output, fields},
    worktree::{self, SessionWorktree},
};
use pivor_core::{
    ApiError, HandoffTaskRequest, HandoffWorkspace, TaskHandoff, TaskRecord, TaskState,
};
use serde_json::{Value, json};
use std::path::Path;

const MAX_SOURCE_PROMPT: usize = 4 * 1024;
const MAX_SOURCE_OUTPUT: usize = 8 * 1024;
const MAX_PATHS: usize = 32;
const MAX_PATH_BYTES: usize = 8 * 1024;
const PATH_BUFFER_LIMIT: usize = MAX_PATH_BYTES + MAX_PATHS + 1;

impl super::TaskManager {
    pub(super) async fn handoff_source(&self, id: &str) -> Result<TaskRecord, ApiError> {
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
    if workspace == HandoffWorkspace::Original && include_changes {
        return Err(ApiError::new(
            "invalid_request",
            "include_changes requires workspace: source. Omit it when switching to the original directory",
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
        include_prompt: request.include_prompt.unwrap_or_default(),
        include_output: request.include_output.unwrap_or_default(),
        include_changes,
        worktree_owner_session_id: shares_worktree.then(|| {
            source
                .borrowed_worktree_owner()
                .unwrap_or(&source.session_id)
                .to_owned()
        }),
    })
}

pub(super) fn source_context(source: &TaskRecord, info: &TaskHandoff) -> Option<Value> {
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
    context: &mut Option<Value>,
) -> Result<(), ApiError> {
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
    if record.parent_task_id.is_none()
        && record
            .handoff
            .as_ref()
            .is_some_and(|info| info.include_changes)
    {
        let changes = changes(cwd, record.worktree_path.is_some())?;
        context.get_or_insert_with(|| json!({}))["live_workspace_changes"] = changes;
    }
    Ok(())
}

fn changes(cwd: &Path, shared_worktree: bool) -> Result<Value, ApiError> {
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
    let mut names = Vec::new();
    append_output(
        git.command().args([
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--relative",
            "--name-only",
            "-z",
            &base,
            "--",
            ".",
        ]),
        false,
        &mut names,
        PATH_BUFFER_LIMIT,
    )
    .map_err(|_| unavailable())?;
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
        &mut names,
        PATH_BUFFER_LIMIT,
    )
    .map_err(|_| unavailable())?;
    let mut paths = Vec::new();
    let mut bytes = 0;
    let mut truncated = false;
    for path in fields(&names) {
        let path = String::from_utf8_lossy(path);
        bytes += path.len();
        if paths.len() == MAX_PATHS || bytes > MAX_PATH_BYTES {
            truncated = true;
            break;
        }
        paths.push(path);
    }
    Ok(json!({
        "base": base,
        "head": head,
        "paths_relative_to_cwd": paths,
        "truncated": truncated,
    }))
}
