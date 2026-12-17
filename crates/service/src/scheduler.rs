use pivor_core::{PermissionMode, QueueWaitReason};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

pub struct ScheduledTask {
    pub id: String,
    pub cwd: PathBuf,
    pub permission: PermissionMode,
    pub blocked_by: Option<String>,
}

impl ScheduledTask {
    fn overlaps(&self, cwd: &Path) -> bool {
        self.cwd.starts_with(cwd) || cwd.starts_with(&self.cwd)
    }

    fn conflicts(&self, other: &Self) -> bool {
        (self.permission == PermissionMode::AllowEdits
            || other.permission == PermissionMode::AllowEdits)
            && self.overlaps(&other.cwd)
    }
}

pub struct Scheduler {
    pub limit: u32,
    pub allow_concurrent_directory_writes: bool,
    queued: Vec<ScheduledTask>,
    running: HashMap<String, ScheduledTask>,
    unconfirmed_writes: HashMap<String, PathBuf>,
}

impl Default for Scheduler {
    fn default() -> Self {
        Self {
            limit: 1,
            allow_concurrent_directory_writes: false,
            queued: Vec::new(),
            running: HashMap::new(),
            unconfirmed_writes: HashMap::new(),
        }
    }
}

impl Scheduler {
    pub fn enqueue_group(
        &mut self,
        mut target: ScheduledTask,
        prerequisite: Option<ScheduledTask>,
    ) {
        target.blocked_by = prerequisite.as_ref().map(|task| task.id.clone());
        self.queued.extend(prerequisite);
        self.queued.push(target);
    }

    pub fn resolve_dependency(&mut self, task_id: &str, dependency_id: &str) -> bool {
        let Some(task) = self.queued.iter_mut().find(|task| task.id == task_id) else {
            return false;
        };
        if task.blocked_by.as_deref() != Some(dependency_id) {
            return false;
        }
        task.blocked_by = None;
        true
    }

    pub fn uses_worktree(&self, path: &str) -> bool {
        self.queued
            .iter()
            .chain(self.running.values())
            .any(|task| task.cwd.starts_with(path))
            || self
                .unconfirmed_writes
                .values()
                .any(|cwd| cwd.starts_with(path))
    }

    pub fn position(&self, id: &str) -> Option<u32> {
        self.queued
            .iter()
            .position(|task| task.id == id)
            .map(|position| position as u32 + 1)
    }

    pub fn wait_reason(&self, id: &str) -> Option<QueueWaitReason> {
        let index = self.queued.iter().position(|task| task.id == id)?;
        let task = &self.queued[index];
        if task.blocked_by.is_some() {
            Some(QueueWaitReason::ContextSummary)
        } else if self.running.len() >= self.limit as usize {
            Some(QueueWaitReason::Capacity)
        } else if self.directory_conflict(index, task) {
            Some(QueueWaitReason::DirectoryConflict)
        } else {
            None
        }
    }

    fn directory_conflict(&self, index: usize, task: &ScheduledTask) -> bool {
        self.conflicts_with_unconfirmed_write(task)
            || (!self.allow_concurrent_directory_writes
                && (self.running.values().any(|running| task.conflicts(running))
                    || self.queued[..index].iter().any(|earlier| {
                        task.conflicts(earlier) && !self.conflicts_with_unconfirmed_write(earlier)
                    })))
    }

    fn conflicts_with_unconfirmed_write(&self, task: &ScheduledTask) -> bool {
        task.permission == PermissionMode::AllowEdits
            && self
                .unconfirmed_writes
                .values()
                .any(|cwd| task.overlaps(cwd))
    }

    pub fn acquire(&mut self, id: &str) -> bool {
        if self.running.len() >= self.limit as usize {
            return false;
        }
        let position = self.queued.iter().enumerate().position(|(index, task)| {
            task.blocked_by.is_none() && !self.directory_conflict(index, task)
        });
        let Some(position) = position else {
            return false;
        };
        if self.queued[position].id != id {
            return false;
        }
        let task = self.queued.remove(position);
        self.running.insert(task.id.clone(), task);
        true
    }

    pub fn release(&mut self, id: &str) {
        self.queued.retain(|task| task.id != id);
        self.running.remove(id);
    }

    pub fn protect_unconfirmed_write(&mut self, id: String, cwd: PathBuf) {
        self.unconfirmed_writes.insert(id, cwd);
    }

    pub fn release_removed_history(&mut self, ids: &HashSet<String>) {
        self.unconfirmed_writes.retain(|id, _| !ids.contains(id));
    }
}

#[cfg(test)]
mod tests;
