use super::{Active, TaskManager};
use crate::{
    adapters::interaction::{Action, Interaction, NativeApproval},
    clis::ParsedOutput,
};
use pivor_core::*;
use serde_json::Value;
use std::{path::Path, time::Duration};
use tokio::{
    io::AsyncWriteExt,
    process::ChildStdin,
    sync::oneshot,
    time::{Instant, timeout},
};

const APPROVAL_SECS: u64 = 120;

pub(super) struct Decision {
    response: ApprovalResponse,
    receipt: oneshot::Sender<Result<(), ApiError>>,
}

fn stale() -> ApiError {
    ApiError::new(
        "approval_closed",
        "The request was already handled, expired, or withdrawn",
    )
}

impl TaskManager {
    pub async fn answer_approval(
        &self,
        id: &str,
        response: ApprovalResponse,
    ) -> Result<(), ApiError> {
        let active = self
            .0
            .active
            .lock()
            .await
            .get(id)
            .cloned()
            .ok_or_else(stale)?;
        {
            let task = active.record.lock().await;
            if task.state != TaskState::WaitingInput
                || !task
                    .approvals
                    .iter()
                    .any(|a| a.request_id == response.request_id && a.detail.is_some())
            {
                return Err(stale());
            }
        }
        let (receipt, rx) = oneshot::channel();
        active
            .decisions
            .try_send(Decision { response, receipt })
            .map_err(|_| stale())?;
        rx.await.map_err(|_| stale())?
    }
}

struct Pending {
    request_id: String,
    request: NativeApproval,
    deadline: Instant,
}

pub(super) struct Channel<'a> {
    manager: &'a TaskManager,
    active: &'a Active,
    input: Option<ChildStdin>,
    adapter: Interaction,
    pending: Vec<Pending>,
    awaiting_result: Vec<String>,
    seen: Vec<Value>,
    startup: Option<Instant>,
}

impl<'a> Channel<'a> {
    pub async fn open(
        manager: &'a TaskManager,
        active: &'a Active,
        input: Option<ChildStdin>,
        config: &CliConfig,
        task: &StartTaskRequest,
        cwd: &Path,
        session: Option<&str>,
    ) -> Result<Self, ApiError> {
        let (adapter, init) = Interaction::start(config, task, cwd, session)?;
        let mut channel = Self {
            manager,
            active,
            input,
            adapter,
            pending: Vec::new(),
            awaiting_result: Vec::new(),
            seen: Vec::new(),
            startup: Some(Instant::now() + Duration::from_secs(30)),
        };
        channel.send(&init).await?;
        Ok(channel)
    }

    pub fn waiting_for_input(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.pending
            .iter()
            .map(|p| p.deadline)
            .chain(self.startup)
            .min()
    }

    async fn send(&mut self, frame: &Value) -> Result<(), ApiError> {
        let stdin = self.input.as_mut().ok_or_else(stale)?;
        let mut bytes = Vec::new();
        for value in frame
            .as_array()
            .map_or(std::slice::from_ref(frame), Vec::as_slice)
        {
            serde_json::to_writer(&mut bytes, value).map_err(crate::internal)?;
            bytes.push(b'\n');
        }
        timeout(Duration::from_secs(3), stdin.write_all(&bytes))
            .await
            .map_err(|_| {
                ApiError::new("approval_protocol", "Interactive CLI stopped reading input")
            })?
            .map_err(crate::internal)
    }

    pub async fn cancel(&mut self) {
        if let Some(frame) = self
            .adapter
            .cancel(self.pending.iter().map(|p| &p.request.id))
        {
            let _ = timeout(Duration::from_millis(250), self.send(&frame)).await;
        }
        self.input.take();
    }

    async fn save(&self, task: &mut TaskRecord) -> Result<(), ApiError> {
        task.state = if self.active.cancel.is_cancelled() {
            TaskState::Cancelling
        } else if task.approvals.iter().any(|a| a.detail.is_some()) {
            TaskState::WaitingInput
        } else {
            TaskState::Running
        };
        task.updated_at = crate::now();
        self.manager.0.store.save_task(task.clone()).await?;
        self.manager.publish(task, None);
        self.active.changed.notify_waiters();
        Ok(())
    }

    pub async fn decide(&mut self, decision: Decision) -> Result<(), ApiError> {
        let Decision { response, receipt } = decision;
        let mut task = self.active.record.lock().await;
        let Some(index) = self
            .pending
            .iter()
            .position(|p| p.request_id == response.request_id && p.deadline > Instant::now())
        else {
            let _ = receipt.send(Err(stale()));
            return Ok(());
        };
        if self.active.cancel.is_cancelled() {
            return Ok(());
        }
        let approval = task
            .approvals
            .iter_mut()
            .find(|a| a.request_id == response.request_id && a.detail.is_some())
            .ok_or_else(stale)?;
        let pending = self.pending.remove(index);
        let frame = match response.decision {
            ApprovalDecision::ApproveOnce => pending.request.allow,
            ApprovalDecision::Deny => pending.request.deny,
        };
        self.send(&frame).await?;
        self.awaiting_result.push(pending.request.item);
        approval.detail = None;
        approval.decision = Some(response.decision);
        self.save(&mut task).await?;
        let _ = receipt.send(Ok(()));
        Ok(())
    }

    async fn withdraw(&mut self, index: usize) -> Result<(), ApiError> {
        let pending = self.pending.remove(index);
        let mut task = self.active.record.lock().await;
        if let Some(a) = task
            .approvals
            .iter_mut()
            .find(|a| a.request_id == pending.request_id)
        {
            a.detail = None;
        }
        self.save(&mut task).await
    }

    pub async fn receive(
        &mut self,
        line: &str,
        output: &mut ParsedOutput,
    ) -> Result<bool, ApiError> {
        if output.completed {
            return Ok(false);
        }
        match self.adapter.receive(line, output)? {
            Action::Ignore => return Ok(false),
            Action::Started(frame) => {
                if let Some(frame) = frame {
                    self.send(&frame).await?;
                }
                self.startup = None;
            }
            Action::Send(frame) => {
                self.send(&frame).await?;
                if output.steps.is_empty() && output.session_id.is_none() {
                    return Ok(false);
                }
            }
            Action::Update => {}
            Action::Resolved(id) => {
                if let Some(i) = self.pending.iter().position(|p| p.request.id == id) {
                    self.withdraw(i).await?
                }
                return Ok(false);
            }
            Action::Finished(item) => {
                self.awaiting_result.retain(|id| *id != item);
                while let Some(i) = self.pending.iter().position(|p| p.request.item == item) {
                    self.withdraw(i).await?
                }
            }
            Action::Request(mut request) => {
                if self.seen.contains(&request.id)
                    || self.seen.len() >= 32
                    || self.pending.len() >= 4
                {
                    return Err(ApiError::new(
                        "approval_protocol",
                        "Duplicate or excessive approval requests",
                    ));
                }
                self.seen.push(request.id.clone());
                if request.detail.trim().is_empty()
                    || request.detail.len() > 16384
                    || request.detail.chars().any(|c| {
                        c.is_control() && !matches!(c, '\n' | '\t')
                            || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                    })
                {
                    self.send(&request.deny).await?;
                    return Ok(false);
                }
                let duration = Duration::from_secs(APPROVAL_SECS);
                let approval = TaskApproval {
                    request_id: uuid::Uuid::new_v4().to_string(),
                    kind: request.kind.clone(),
                    expires_at: (chrono::Utc::now() + duration).to_rfc3339(),
                    detail: Some(std::mem::take(&mut request.detail)),
                    decision: None,
                };
                self.pending.push(Pending {
                    request_id: approval.request_id.clone(),
                    request,
                    deadline: Instant::now() + duration,
                });
                let mut task = self.active.record.lock().await;
                if self.active.cancel.is_cancelled() {
                    return Ok(false);
                }
                task.approvals.push(approval);
                self.save(&mut task).await?;
                return Ok(false);
            }
        }
        if output.completed {
            if output.failure.is_none()
                && (!self.pending.is_empty() || !self.awaiting_result.is_empty())
            {
                return Err(ApiError::new(
                    "approval_protocol",
                    "CLI ended without resolving an approval or reporting the operation result",
                ));
            }
            self.input.take();
            self.startup = Some(Instant::now() + Duration::from_secs(5));
        }
        Ok(true)
    }
}
