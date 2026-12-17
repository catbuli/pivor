use super::{Origin, Submission, TaskManager, inputs, policy::WorktreePolicy};
use crate::{
    manager::registration::{PreparedTask, TaskPreparation},
    service_log, worktree,
};
use pivor_core::*;
use std::{
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

pub(super) struct PreparedWorkspace {
    pub(super) execution_cwd: PathBuf,
    pub(super) worktree_path: Option<String>,
    pub(super) worktree_branch: Option<String>,
    pub(super) original_root: Option<PathBuf>,
    pub(super) created: Option<worktree::PreparedWorktree>,
}

impl TaskManager {
    pub(super) async fn commit_submission(
        &self,
        mut submission: Submission,
        cwd: PathBuf,
        mut workspace: PreparedWorkspace,
    ) -> Result<TaskRecord, ApiError> {
        if self.0.stopping.is_cancelled() {
            return Err(Self::stopping_error());
        }
        let id = uuid::Uuid::new_v4().to_string();
        if let Some(tree) = self
            .prepare_submission_worktree(&id, &cwd, &submission)
            .await?
        {
            workspace.execution_cwd = tree.execution_cwd.clone();
            workspace.worktree_path = Some(tree.worktree_root.to_string_lossy().into_owned());
            workspace.worktree_branch = Some(tree.branch.clone());
            workspace.original_root = Some(tree.original_root.clone());
            workspace.created = Some(tree);
        }
        let registered = async {
            submission.request.files = resolve_submission_files(&submission, &workspace)?;
            #[cfg(test)]
            self.wait_before_admission(submission.request.idempotency_key.as_deref(), &id)
                .await;
            self.admit_prepared(id, submission, &workspace).await
        }
        .await;
        if matches!(registered, Ok((_, true))) {
            workspace.created = None;
        } else if let Some(tree) = workspace.created.take() {
            let data_dir = self.0.data_dir.clone();
            service_log::spawn_blocking(move || {
                worktree::discard_worktree(&data_dir, tree, &cwd);
            })
            .await
            .map_err(crate::internal)?;
        }
        let (record, created) = registered?;
        Ok(self.dispatch_receipt(record, created))
    }

    async fn prepare_submission_worktree(
        &self,
        id: &str,
        cwd: &Path,
        submission: &Submission,
    ) -> Result<Option<worktree::PreparedWorktree>, ApiError> {
        let use_default = match submission.worktree_policy {
            WorktreePolicy::Reuse | WorktreePolicy::Original => return Ok(None),
            WorktreePolicy::Explicit => false,
            WorktreePolicy::DefaultIfCommitted => true,
        };
        let data_dir = self.0.data_dir.clone();
        let session_id = id.to_owned();
        let original_cwd = cwd.to_path_buf();
        service_log::spawn_blocking(move || {
            if use_default && !worktree::has_commit(&original_cwd) {
                Ok(None)
            } else {
                worktree::prepare_worktree(&data_dir, &session_id, &original_cwd).map(Some)
            }
        })
        .await
        .map_err(crate::internal)?
        .inspect_err(|error| {
            service_log::record(
                ServiceLogLevel::Warn,
                "service/worktree",
                "Could not create a Git worktree for the task",
                Some(format!(
                    "task_id={id} | cli_id={:?} | {}",
                    submission.input.cli_id, error.code
                )),
            );
        })
    }

    async fn admit_prepared(
        &self,
        id: String,
        submission: Submission,
        workspace: &PreparedWorkspace,
    ) -> Result<(TaskRecord, bool), ApiError> {
        let _guard = self.0.starts.lock().await;
        if let Some(record) = self.recheck_submission(&submission).await? {
            return Ok((record, false));
        }
        let Submission {
            handoff_context,
            summary,
            input,
            permission_context,
            request,
            validator,
            origin,
            canonical_request,
            settings,
            config,
            environment,
            ..
        } = submission;
        let target = PreparedTask::new(TaskPreparation {
            id,
            previous: origin.previous_turn(),
            handoff: origin.handoff().cloned(),
            worktree_path: workspace.worktree_path.clone(),
            worktree_branch: workspace.worktree_branch.clone(),
            permission_context,
            input,
            config,
            request,
            execution_cwd: workspace.execution_cwd.clone(),
            environment,
            validator,
            handoff_context,
            settings: &settings,
        });
        let plan = self.submission_plan(target, summary, &settings);
        self.register_plan(plan, canonical_request, &settings).await
    }

    async fn recheck_submission(
        &self,
        submission: &Submission,
    ) -> Result<Option<TaskRecord>, ApiError> {
        let Submission {
            request,
            canonical_request,
            settings,
            origin,
            worktree_revision,
            handoff_context,
            ..
        } = submission;
        if !self.accepting_tasks() {
            return Err(Self::stopping_error());
        }
        if let Some(task) = self
            .replay_registered(request.idempotency_key.as_deref(), canonical_request)
            .await?
        {
            return Ok(Some(task));
        }
        let current = self.settings().await?;
        if serde_json::to_value(&current).map_err(crate::internal)?
            != serde_json::to_value(settings).map_err(crate::internal)?
        {
            return Err(ApiError::new(
                "settings_changed",
                "Settings changed while preparing this task. Retry with the current settings",
            ));
        }
        match origin {
            Origin::New => {}
            Origin::Resume(previous) => {
                self.resumable_task(&previous.id).await?;
            }
            Origin::Handoff(source, _, _) => {
                self.handoff_source(&source.id).await?;
                if let Some(context) = handoff_context {
                    context.recheck_upstream(self, &source.session_id).await?;
                }
            }
        }
        if origin
            .workspace_source()
            .is_some_and(|task| task.worktree_path.is_some())
            && self.0.worktree_revision.load(Ordering::Relaxed) != *worktree_revision
        {
            return Err(ApiError::new(
                "worktree_changed",
                "A session worktree changed while preparing this task. Retry after checking its current state",
            ));
        }
        Ok(None)
    }
}

fn resolve_submission_files(
    submission: &Submission,
    workspace: &PreparedWorkspace,
) -> Result<Option<Vec<String>>, ApiError> {
    let request = &submission.request;
    let root = workspace
        .worktree_path
        .as_deref()
        .map_or(workspace.execution_cwd.as_path(), Path::new);
    let files = inputs::resolve_files(
        request.files.as_deref(),
        &workspace.execution_cwd,
        root,
        workspace.original_root.as_deref(),
    )?;
    if files != request.files {
        inputs::validate_known_input(
            &request.prompt,
            files.as_deref(),
            submission.input.instructions.as_deref(),
        )?;
    }
    Ok(files)
}
