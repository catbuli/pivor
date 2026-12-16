use super::*;
use serde_json::json;
use std::collections::{HashMap, VecDeque};

#[derive(Default)]
pub(super) struct Forms {
    owned: VecDeque<String>,
    offered: HashMap<String, String>,
    challenges: HashMap<String, (String, String)>,
}

fn invalid() -> McpError {
    McpError::invalid_params(
        "The approval response does not match a pending form on this connection",
        None,
    )
}

fn decision(value: ElicitResult) -> Result<ApprovalDecision, McpError> {
    match value.action {
        ElicitationAction::Accept => {
            match value.content.as_ref().and_then(|c| c["decision"].as_str()) {
                Some("approve_once") => Ok(ApprovalDecision::ApproveOnce),
                Some("deny") => Ok(ApprovalDecision::Deny),
                _ => Err(invalid()),
            }
        }
        ElicitationAction::Decline | ElicitationAction::Cancel => Ok(ApprovalDecision::Deny),
        _ => Err(invalid()),
    }
}

impl Forms {
    fn register(&mut self, task_id: &str) {
        if self.owned.iter().any(|id| id == task_id) {
            return;
        }
        if self.owned.len() >= 128
            && let Some(first) = self.owned.pop_front()
        {
            self.challenges.retain(|_, (id, _)| *id != first);
            self.offered.remove(&first);
        }
        self.owned.push_back(task_id.to_owned());
    }

    fn offer(&mut self, task_id: &str, request_id: &str) -> bool {
        if !self.owned.iter().any(|id| id == task_id)
            || self.offered.get(task_id).is_some_and(|id| id == request_id)
        {
            return false;
        }
        self.offered.insert(task_id.into(), request_id.into());
        self.challenges.retain(|_, (id, _)| id != task_id);
        true
    }

    fn challenge(&mut self, task_id: &str, request_id: &str) -> String {
        let state = uuid::Uuid::new_v4().to_string();
        self.challenges
            .insert(state.clone(), (task_id.into(), request_id.into()));
        state
    }

    fn consume(
        &mut self,
        task_id: &str,
        state: &str,
        mut answers: InputResponses,
    ) -> Result<Option<ApprovalResponse>, McpError> {
        let (owner, id) = self.challenges.get(state).ok_or_else(invalid)?;
        if owner != task_id
            || answers.len() > 1
            || (!answers.is_empty() && !answers.contains_key(id))
        {
            return Err(invalid());
        }
        let request_id = id.clone();
        self.challenges.remove(state);
        let Some(decision) = answers
            .remove(&request_id)
            .and_then(|answer| serde_json::from_value(answer).ok())
            .and_then(|value| decision(value).ok())
        else {
            return Ok(None);
        };
        Ok(Some(ApprovalResponse {
            request_id,
            decision,
        }))
    }
}

impl PivorMcp {
    pub(super) fn dispatched(
        &self,
        mode: ResponseMode,
        task: Result<TaskRecord, ApiError>,
        view: View,
    ) -> Result<CallToolResult, McpError> {
        if let Ok(record) = &task
            && record.dispatch_created == Some(true)
            && record.interactive_approval
            && !record.state.is_terminal()
        {
            self.forms.lock().unwrap().register(&record.id)
        }
        mode.respond(task, view)
    }

    async fn submit(&self, id: &str, response: ApprovalResponse) -> Result<(), McpError> {
        let answer = match &self.backend {
            Backend::Local(manager) => manager.answer_approval(id, response).await,
            Backend::Remote(client) => client.answer_approval(id, &response).await,
        };
        match answer {
            Ok(()) => Ok(()),
            Err(e) if e.code == "approval_closed" => Ok(()),
            Err(e) => Err(McpError::internal_error(e.message, None)),
        }
    }

    pub(super) async fn answer_form(
        &self,
        id: &str,
        state: Option<String>,
        answers: Option<InputResponses>,
    ) -> Result<(), McpError> {
        if state.is_none() && answers.is_none() {
            return Ok(());
        }
        if self.nested {
            return Err(invalid());
        }
        let response = self.forms.lock().unwrap().consume(
            id,
            &state.ok_or_else(invalid)?,
            answers.unwrap_or_default(),
        )?;
        if let Some(response) = response {
            self.submit(id, response).await?;
        }
        Ok(())
    }

    pub(super) async fn review(
        &self,
        task: &TaskRecord,
        context: &RequestContext<RoleServer>,
    ) -> Result<Option<CallToolResponse>, McpError> {
        let Some(approval) = task.pending_approval() else {
            return Ok(None);
        };
        let modern = context
            .protocol_version()
            .is_some_and(|v| v >= ProtocolVersion::V_2026_07_28);
        if self.nested || (modern && matches!(self.backend, Backend::Local(_))) {
            return Ok(None);
        }
        let Some(cap) = context.client_capabilities().and_then(|c| c.elicitation) else {
            return Ok(None);
        };
        if (cap.form.is_none() && cap.url.is_some())
            || !self
                .forms
                .lock()
                .unwrap()
                .offer(&task.id, &approval.request_id)
        {
            return Ok(None);
        }
        let kind = match approval.kind {
            ApprovalKind::Command => "Command / 命令",
            ApprovalKind::FileChange => "File change / 文件修改",
        };
        let message = format!(
            "Pivor · {} · {}\n{}\n{}\n{}\n\nApprove once only / 仅本次有效\n{}",
            task.cli_id
                .display_name_with_agent(task.agent_name.as_deref()),
            task.id,
            task.execution_cwd.as_deref().unwrap_or(&task.cwd),
            kind,
            approval.detail.as_deref().unwrap_or_default(),
            approval.expires_at
        );
        let params: ElicitRequestParams = serde_json::from_value(json!({
            "mode": "form",
            "message": message,
            "requestedSchema": {
                "type": "object",
                "properties": {
                    "decision": {
                        "type": "string",
                        "title": "Allow this operation once? / 是否批准本次操作？",
                        "enum": ["deny","approve_once"]
                    }
                },
                "required": ["decision"]
            }
        }))
        .map_err(|_| McpError::internal_error("Invalid approval form", None))?;
        if modern {
            let state = self
                .forms
                .lock()
                .unwrap()
                .challenge(&task.id, &approval.request_id);
            let mut requests = InputRequests::new();
            requests.insert(
                approval.request_id.clone(),
                InputRequest::Elicitation(ElicitRequest::new(params)),
            );
            return Ok(Some(
                InputRequiredResult::new(Some(requests), Some(state)).into(),
            ));
        }
        let request = context.peer.create_elicitation(params);
        tokio::pin!(request);
        loop {
            tokio::select! {
                answer = &mut request => {
                    let Ok(answer) = answer else { return Ok(None) };
                    let Ok(decision) = decision(answer) else { return Ok(None) };
                    let response = ApprovalResponse {
                        request_id: approval.request_id.clone(),
                        decision,
                    };
                    self.submit(&task.id, response).await?;
                    return Ok(None)
                }
                _ = tokio::time::sleep(Duration::from_secs(1)) => {
                    let current = self.task_view(&task.id, TaskQuery::default()).await;
                    let pending = current.as_ref().ok().and_then(TaskRecord::pending_approval);
                    if pending.is_none_or(|a| a.request_id != approval.request_id) {
                        return Ok(None)
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_is_bound_to_connection_task_and_request_and_consumed_once() {
        let mut forms = Forms::default();
        let state = forms.challenge("a", "req");
        let answers = InputResponses::from([(
            "req".into(),
            json!({"action":"accept","content":{"decision":"approve_once"}}),
        )]);
        assert!(
            Forms::default()
                .consume("a", &state, answers.clone())
                .is_err()
        );
        assert!(forms.consume("b", &state, answers.clone()).is_err());
        assert!(
            forms
                .consume(
                    "a",
                    &state,
                    InputResponses::from([("wrong".into(), json!({}))])
                )
                .is_err()
        );
        assert_eq!(
            forms
                .consume("a", &state, answers.clone())
                .unwrap()
                .unwrap()
                .decision,
            ApprovalDecision::ApproveOnce
        );
        assert!(forms.consume("a", &state, answers).is_err());
        assert_eq!(
            decision(ElicitResult::new(ElicitationAction::Cancel)).unwrap(),
            ApprovalDecision::Deny
        );
        assert!(decision(ElicitResult::new(ElicitationAction::Accept)).is_err());
    }

    #[test]
    fn invalid_form_content_leaves_the_decision_to_the_desktop() {
        let mut forms = Forms::default();
        forms.register("a");
        assert!(forms.offer("a", "first"));
        let state = forms.challenge("a", "first");
        let malformed = InputResponses::from([("first".into(), json!({"action":"accept"}))]);
        assert!(forms.consume("a", &state, malformed).unwrap().is_none());
        assert!(forms.consume("a", &state, InputResponses::new()).is_err());
        assert!(!forms.offer("a", "first"));
        assert!(forms.offer("a", "second"));
    }
}
