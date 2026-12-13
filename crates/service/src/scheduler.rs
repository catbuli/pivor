use pivor_core::PermissionMode;
use std::{collections::HashMap, path::PathBuf};

pub struct ScheduledTask {
    pub id: String,
    pub cwd: PathBuf,
    pub permission: PermissionMode,
}

impl ScheduledTask {
    fn conflicts(&self, other: &Self) -> bool {
        (self.permission == PermissionMode::AllowEdits
            || other.permission == PermissionMode::AllowEdits)
            && (self.cwd.starts_with(&other.cwd) || other.cwd.starts_with(&self.cwd))
    }
}

pub struct Scheduler {
    pub limit: u32,
    pub allow_concurrent_directory_writes: bool,
    queued: Vec<ScheduledTask>,
    running: HashMap<String, ScheduledTask>,
}

impl Default for Scheduler {
    fn default() -> Self {
        Self {
            limit: 1,
            allow_concurrent_directory_writes: false,
            queued: Vec::new(),
            running: HashMap::new(),
        }
    }
}

impl Scheduler {
    pub fn enqueue(&mut self, task: ScheduledTask) {
        self.queued.push(task);
    }

    pub fn uses_worktree(&self, path: &str) -> bool {
        self.queued
            .iter()
            .chain(self.running.values())
            .any(|task| task.cwd.starts_with(path))
    }

    pub fn position(&self, id: &str) -> Option<u32> {
        self.queued
            .iter()
            .position(|task| task.id == id)
            .map(|position| position as u32 + 1)
    }

    pub fn acquire(&mut self, id: &str) -> bool {
        if self.running.len() >= self.limit as usize {
            return false;
        }
        let position = self.queued.iter().enumerate().position(|(index, task)| {
            self.allow_concurrent_directory_writes
                || (!self.running.values().any(|running| task.conflicts(running))
                    && !self.queued[..index]
                        .iter()
                        .any(|earlier| task.conflicts(earlier)))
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
}

#[cfg(test)]
mod tests;
