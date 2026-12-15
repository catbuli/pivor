use crate::{
    executables::ExecutableDiscovery,
    scheduler::Scheduler,
    service_log::{self, ServiceLog},
    storage::Store,
    worktree,
};
use pivor_core::*;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{Mutex, Notify, broadcast},
    time::Instant,
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

mod approvals;
mod configuration;
mod execution;
mod handoff;
mod history;
mod inputs;
mod login;
mod output;
mod submission;
#[cfg(all(test, unix))]
mod tests;
mod validation;

const TASK_INACTIVITY_SECS: std::ops::RangeInclusive<u32> = 1..=86_400;

struct Active {
    decisions: tokio::sync::mpsc::Sender<approvals::Decision>,
    validator: Option<jsonschema::Validator>,
    record: Mutex<TaskRecord>,
    cancel: CancellationToken,
    changed: Notify,
    persistence_failed: AtomicBool,
}

struct Inner {
    origin: ServiceOrigin,
    store: Store,
    log: Arc<ServiceLog>,
    data_dir: PathBuf,
    active: Mutex<HashMap<String, Arc<Active>>>,
    scheduler: Mutex<Scheduler>,
    schedule_changed: Notify,
    task_updates: broadcast::Sender<TaskStreamEvent>,
    starts: Arc<Mutex<()>>,
    cli_logins: HashMap<CliId, Mutex<()>>,
    submissions: TaskTracker,
    worktree_revision: AtomicU64,
    stopping: CancellationToken,
    executables: ExecutableDiscovery,
    models: crate::models::ModelDiscovery,
}

#[derive(Clone)]
pub struct TaskManager(Arc<Inner>);

impl TaskManager {
    pub(crate) fn new(
        store: Store,
        data_dir: PathBuf,
        log: Arc<ServiceLog>,
        origin: ServiceOrigin,
    ) -> Self {
        let model_cache = data_dir.join("model-catalog-cache.json");
        Self(Arc::new(Inner {
            origin,
            store,
            log,
            data_dir,
            active: Mutex::new(HashMap::new()),
            scheduler: Mutex::new(Scheduler::default()),
            schedule_changed: Notify::new(),
            task_updates: broadcast::channel(256).0,
            starts: Arc::new(Mutex::new(())),
            cli_logins: CliId::ALL
                .into_iter()
                .map(|id| (id, Mutex::new(())))
                .collect(),
            submissions: TaskTracker::new(),
            worktree_revision: AtomicU64::new(0),
            stopping: CancellationToken::new(),
            executables: ExecutableDiscovery::default(),
            models: crate::models::ModelDiscovery::with_cache_path(model_cache),
        }))
    }

    pub(crate) async fn with_service_log<T>(&self, operation: impl Future<Output = T>) -> T {
        service_log::CURRENT
            .scope(self.0.log.clone(), operation)
            .await
    }

    pub fn subscribe(&self) -> broadcast::Receiver<TaskStreamEvent> {
        self.0.task_updates.subscribe()
    }

    fn publish(&self, task: &TaskRecord, sequence: Option<u32>) {
        self.publish_update(task, sequence, None);
    }

    fn publish_update(
        &self,
        task: &TaskRecord,
        sequence: Option<u32>,
        notice: Option<TaskStreamNotice>,
    ) {
        if self.0.task_updates.receiver_count() != 0 {
            let _ = self.0.task_updates.send(TaskStreamEvent {
                task_id: task.id.clone(),
                session_id: task.session_id.clone(),
                state: task.state,
                updated_at: task.updated_at.clone(),
                sequence,
                notice,
            });
        }
    }

    pub async fn record_connection(&self, event: McpConnectionEvent) -> Result<(), ApiError> {
        crate::diagnostics::record_connection(&self.0.store, event).await
    }

    pub(crate) fn origin(&self) -> ServiceOrigin {
        self.0.origin
    }

    fn accepting_tasks(&self) -> bool {
        !self.0.stopping.is_cancelled()
            && (self.origin() != ServiceOrigin::Desktop
                || matches!(pivor_client::desktop_running(&self.0.data_dir), Ok(true)))
    }

    pub async fn active_count(&self) -> u32 {
        self.0
            .active
            .lock()
            .await
            .values()
            .filter(|active| !active.persistence_failed.load(Ordering::Relaxed))
            .count() as u32
    }

    pub async fn task(&self, id: &str) -> Result<TaskRecord, ApiError> {
        let active = self.0.active.lock().await.get(id).cloned();
        if let Some(active) = active {
            return Ok(self.active_record(&active).await);
        }
        self.0.store.task(id.into()).await
    }

    async fn active_record(&self, active: &Active) -> TaskRecord {
        let mut record = active.record.lock().await.clone();
        if record.state == TaskState::Queued {
            record.queue_position = self.0.scheduler.lock().await.position(&record.id);
        }
        record
    }

    pub async fn tasks(&self) -> Result<Vec<TaskRecord>, ApiError> {
        let active: Vec<_> = self.0.active.lock().await.values().cloned().collect();
        let mut tasks: HashMap<_, _> = self
            .0
            .store
            .tasks()
            .await?
            .into_iter()
            .map(|task| (task.id.clone(), task))
            .collect();
        for entry in active {
            let task = self.active_record(&entry).await;
            tasks.insert(task.id.clone(), task);
        }
        let mut tasks: Vec<_> = tasks.into_values().collect();
        tasks.sort_by(|left, right| {
            right
                .created_at
                .cmp(&left.created_at)
                .then(right.id.cmp(&left.id))
        });
        Ok(tasks)
    }

    pub async fn task_activity(&self) -> Result<Vec<TaskActivitySummary>, ApiError> {
        let active: Vec<_> = self.0.active.lock().await.values().cloned().collect();
        let mut tasks: HashMap<_, _> = self
            .0
            .store
            .task_activity()
            .await?
            .into_iter()
            .map(|(created_at, task)| (task.id.clone(), (created_at, task)))
            .collect();
        for entry in active {
            let record = entry.record.lock().await;
            if tasks
                .get(&record.id)
                .is_some_and(|(_, task)| task.state.is_terminal())
            {
                continue;
            }
            let mut summary = TaskActivitySummary::from(&*record);
            summary.stop_unconfirmed = crate::adapters::stop_unconfirmed(
                record.cli_id,
                record.state,
                record.started_at.is_some(),
                false,
            );
            tasks.insert(record.id.clone(), (record.created_at.clone(), summary));
        }
        let mut tasks: Vec<_> = tasks.into_values().collect();
        tasks.sort_by(|(left_created, left), (right_created, right)| {
            right_created.cmp(left_created).then(right.id.cmp(&left.id))
        });
        Ok(tasks.into_iter().map(|(_, task)| task).collect())
    }

    pub async fn active_tasks(&self) -> Vec<TaskRecord> {
        let active: Vec<_> = self.0.active.lock().await.values().cloned().collect();
        let mut tasks = Vec::with_capacity(active.len());
        for entry in active {
            let mut task = entry.record.lock().await.clone();
            if task.state.is_terminal() {
                continue;
            }
            if task.state == TaskState::Queued {
                task.queue_position = self.0.scheduler.lock().await.position(&task.id);
            }
            task.output.clear();
            task.events.clear();
            task.clear_approval_details();
            tasks.push(task);
        }
        tasks
    }

    pub async fn prepare_shutdown(&self, mut expected: Vec<String>) -> Result<(), ApiError> {
        let _guard = self.0.starts.lock().await;
        let active: Vec<_> = self.0.active.lock().await.values().cloned().collect();
        let mut current = Vec::new();
        for task in active {
            let task = task.record.lock().await;
            if !task.state.is_terminal() {
                current.push(task.id.clone());
            }
        }
        expected.sort();
        current.sort();
        if expected != current {
            return Err(ApiError::new(
                "service_tasks_changed",
                "The active tasks have changed. Review and confirm again",
            ));
        }
        self.0.stopping.cancel();
        Ok(())
    }

    pub async fn sessions(&self, request: ListSessionsRequest) -> Result<SessionList, ApiError> {
        let mut list = self.0.store.sessions(request).await?;
        for session in &mut list.sessions {
            self.refresh_session_summary(session).await;
        }
        Ok(list)
    }

    pub async fn session(&self, request: GetSessionRequest) -> Result<SessionDetail, ApiError> {
        let mut detail = self.0.store.session(request).await?;
        self.refresh_session_summary(&mut detail.session).await;
        for summary in &mut detail.tasks {
            if let Some(task) = self.in_memory_terminal(&summary.id).await {
                summary.state = task.state;
                summary.updated_at = task.updated_at;
                summary.output_preview = crate::storage::session_preview(&task.output, 256);
            }
        }
        Ok(detail)
    }

    async fn refresh_session_summary(&self, summary: &mut SessionSummary) {
        if let Some(task) = self.in_memory_terminal(&summary.latest_task_id).await {
            summary.state = task.state;
            summary.updated_at = task.updated_at;
            summary.has_native_session = task
                .provider_session_id
                .is_some_and(|id| !id.trim().is_empty());
        }
    }

    async fn in_memory_terminal(&self, id: &str) -> Option<TaskRecord> {
        let active = self.0.active.lock().await.get(id).cloned()?;
        let task = active.record.lock().await;
        task.state.is_terminal().then(|| task.clone())
    }

    async fn worktree_usage(&self, id: String) -> Result<(TaskRecord, bool), ApiError> {
        let (task, active) = self.0.store.session_worktree_task(id).await?;
        let in_use = match &task.worktree_path {
            Some(path) => active || self.0.scheduler.lock().await.uses_worktree(path),
            None => active,
        };
        Ok((task, in_use))
    }

    pub async fn session_worktree(&self, id: String) -> Result<SessionWorktreeStatus, ApiError> {
        let (task, active) = self.worktree_usage(id).await?;
        let data_dir = self.0.data_dir.clone();
        service_log::spawn_blocking(move || {
            worktree::SessionWorktree::open(&data_dir, &task)?.status(active)
        })
        .await
        .map_err(crate::internal)?
    }

    pub async fn cleanup_session_worktree(
        &self,
        id: String,
        request: CleanupWorktreeRequest,
    ) -> Result<(), ApiError> {
        let guard = self.0.starts.clone().lock_owned().await;
        let (task, active) = self.worktree_usage(id).await?;
        if active {
            return Err(ApiError::new(
                "session_busy",
                "Wait for all tasks using this worktree to finish",
            ));
        }
        let data_dir = self.0.data_dir.clone();
        let manager = self.clone();
        service_log::spawn_blocking(move || {
            let _guard = guard;
            manager.0.worktree_revision.fetch_add(1, Ordering::Relaxed);
            worktree::SessionWorktree::open(&data_dir, &task)?.cleanup(request)
        })
        .await
        .map_err(crate::internal)?
    }

    pub async fn cancel(&self, id: &str) -> Result<TaskRecord, ApiError> {
        let active = self.0.active.lock().await.get(id).cloned();
        if let Some(active) = active {
            let mut task = active.record.lock().await;
            if !task.state.is_terminal() {
                active.cancel.cancel();
                task.clear_approval_details();
                task.state = TaskState::Cancelling;
                task.updated_at = crate::now();
                self.0.store.save_task(task.clone()).await?;
                self.publish(&task, None);
                active.changed.notify_waiters();
            }
            return Ok(task.clone());
        }
        self.task(id).await
    }

    pub async fn wait(&self, id: &str, seconds: u32) -> Result<TaskRecord, ApiError> {
        let deadline = Instant::now() + Duration::from_secs(seconds.min(50) as u64);
        loop {
            let active = self.0.active.lock().await.get(id).cloned();
            let Some(active) = active else {
                return self.task(id).await;
            };
            let changed = active.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let record = active.record.lock().await.clone();
            if record.state.is_terminal() || record.pending_approval().is_some() {
                return Ok(record);
            }
            if tokio::time::timeout_at(deadline, changed).await.is_err() {
                return self.task(id).await;
            }
        }
    }

    pub async fn shutdown(&self) {
        {
            let _guard = self.0.starts.lock().await;
            self.0.stopping.cancel();
            self.0.submissions.close();
        }
        self.0.submissions.wait().await;
        for active in self.0.active.lock().await.values() {
            active.cancel.cancel();
        }
        while self.active_count().await > 0 {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
}
