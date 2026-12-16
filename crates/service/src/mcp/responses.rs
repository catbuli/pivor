use super::{CallToolResult, McpError, result};
use pivor_core::*;
use rmcp::schemars::{self, JsonSchema};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Clone, Copy, Default, Deserialize, serde::Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(super) enum ResponseMode {
    #[default]
    Full,
    Compact,
}

#[derive(JsonSchema)]
pub(super) struct TaskInput<T> {
    #[serde(default)]
    #[schemars(
        description = "Prefer compact for a task receipt, progress, or a result page. Omit for the full task record."
    )]
    pub response_mode: ResponseMode,
    #[serde(flatten)]
    pub request: T,
}

impl<'de, T: serde::de::DeserializeOwned> Deserialize<'de> for TaskInput<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let mut fields = serde_json::Map::<String, Value>::deserialize(deserializer)?;
        let response_mode = fields
            .remove("response_mode")
            .map(serde_json::from_value)
            .transpose()
            .map_err(D::Error::custom)?
            .unwrap_or_default();
        let request = T::deserialize(Value::Object(fields)).map_err(D::Error::custom)?;
        Ok(Self {
            response_mode,
            request,
        })
    }
}

#[derive(Clone, Copy)]
pub(super) enum View {
    Start,
    Resume,
    Handoff,
    Status(u32),
    Wait,
    Result,
    Cancel,
}

impl ResponseMode {
    pub fn respond(
        self,
        task: Result<TaskRecord, ApiError>,
        view: View,
    ) -> Result<CallToolResult, McpError> {
        match self {
            Self::Full => result(task.map(|mut task| {
                task.clear_approval_details();
                task
            })),
            Self::Compact => result(task.map(|task| compact(&task, view))),
        }
    }
}

fn compact(task: &TaskRecord, view: View) -> Value {
    let mut response = json!({
        "id": task.id,
        "session_id": task.session_id,
        "cli_id": task.cli_id,
        "state": task.state,
        "permission": task.permission,
        "uses_worktree": task.worktree_path.is_some(),
    });
    if let Some(id) = &task.agent_id {
        response["agent_id"] = json!(id);
    }
    if let Some(name) = &task.agent_name {
        response["agent_name"] = json!(name);
    }
    if let Some(reason) = task.agent_fallback_reason {
        response["agent_fallback_reason"] = json!(reason);
    }
    let context = task.permission_context.as_ref();
    if task.agent_id.is_some()
        || task.agent_fallback_reason.is_some()
        || matches!(view, View::Start | View::Resume | View::Handoff)
    {
        response["permission_source"] = json!(context.map(|c| c.source));
    }
    if task.interactive_approval {
        response["interactive_approval"] = true.into();
        if task.pending_approval().is_some() {
            response["next"] = "review_in_pivor".into();
        }
    }
    if task.borrowed_worktree_owner().is_some() {
        response["borrowed_worktree"] = true.into();
    }
    if task.cli_id == CliId::Hermes
        && matches!(task.state, TaskState::Cancelling | TaskState::Interrupted)
    {
        response["warning"] = "hermes_stop_unconfirmed".into();
    }
    if !matches!(view, View::Result | View::Cancel)
        && let Some(position) = task.queue_position
    {
        response["queue_position"] = position.into();
    }
    if let Some(reason) = task.queue_wait_reason {
        response["queue_wait_reason"] = json!(reason);
    }
    if let Some(status) = task
        .handoff
        .as_ref()
        .and_then(|handoff| handoff.summary_status)
    {
        response["summary_status"] = json!(status);
    }
    match view {
        View::Start | View::Resume | View::Handoff => {
            if matches!(view, View::Resume) {
                response["parent_task_id"] = json!(task.parent_task_id);
                response["previous_permission"] =
                    json!(context.and_then(|c| c.previous_permission));
            }
            if matches!(view, View::Handoff)
                && let Some(origin) = &task.handoff
            {
                response["source_task_id"] = json!(origin.source_task_id);
            }
            if !task.state.is_terminal()
                && let Some(command) = &task.wait_command
            {
                response["wait_command"] =
                    format!(r#"{command} >/dev/null && printf '%s\n' '{{"ready":true}}'"#).into();
            }
        }
        View::Status(after) => add_updates(&mut response, &task.events, after),
        View::Wait | View::Cancel => {
            response["next"] = if task.pending_approval().is_some() {
                "review_in_pivor"
            } else if task.state.is_terminal() {
                "task_result"
            } else {
                "task_wait"
            }
            .into();
        }
        View::Result => {
            response["output"] = json!(task.output);
            if let Some(model) = &task.resolved_model {
                response["resolved_model"] = json!(model);
            }
            if let Some(effort) = &task.resolved_reasoning_effort {
                response["resolved_reasoning_effort"] = json!(effort);
            }
            if let Some(validation) = &task.validation {
                response["validation"] = json!(validation);
            }
            response["output_offset"] = json!(task.output_offset);
            response["output_total_bytes"] = json!(task.output_total_bytes);
            if let Some(next) = task.output_next_offset {
                response["output_next_offset"] = next.into();
            }
            response["output_incomplete"] =
                match (task.output_source_truncated, task.output_storage_shortfall) {
                    (Some(true), _) | (_, Some(true)) => true.into(),
                    (Some(false), Some(false)) if task.state == TaskState::Succeeded => {
                        false.into()
                    }
                    _ => Value::Null,
                };
            response["exit_code"] = json!(task.exit_code);
            if let Some(error) = &task.error {
                response["error"] = json!(error);
            }
            if let Some(failure) = &task.failure {
                response["failure"] = json!(failure);
            }
        }
    }
    response
}

fn add_updates(response: &mut Value, events: &[TaskEvent], after: u32) {
    let mut updates = Vec::new();
    let mut cursor = after;
    let mut bytes = 2;
    let mut has_more = false;
    let mut gap = false;
    for event in events.iter().filter(|event| event.sequence > after) {
        gap |= event.sequence > cursor.saturating_add(1);
        if let Some(step) = event.steps.last() {
            let mut title = step.title.split_whitespace().collect::<Vec<_>>().join(" ");
            title.truncate(title.floor_char_boundary(160));
            let update = json!({
                "sequence": event.sequence,
                "state": step.state,
                "title": title,
                "step_count": event.steps.len(),
            });
            bytes += update.to_string().len() + usize::from(!updates.is_empty());
            if updates.len() >= 8 || bytes > 2048 {
                has_more = true;
                break;
            }
            updates.push(update);
        }
        cursor = event.sequence;
    }
    response["updates"] = Value::Array(updates);
    response["next_after_sequence"] = cursor.into();
    response["has_more"] = has_more.into();
    response["events_gap"] = gap.into();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_is_flat_and_does_not_relax_handoff_validation() {
        let mut args = json!({"source_task_id":"1","cli_id":"codex","prompt":"review","response_mode":"compact"});
        let parsed: TaskInput<HandoffTaskRequest> = serde_json::from_value(args.clone()).unwrap();
        assert!(parsed.response_mode == ResponseMode::Compact);
        assert!(
            serde_json::to_value(parsed.request)
                .unwrap()
                .get("response_mode")
                .is_none()
        );
        args["unexpected"] = true.into();
        assert!(serde_json::from_value::<TaskInput<HandoffTaskRequest>>(args).is_err());
        assert!(
            serde_json::from_value::<TaskInput<TaskIdRequest>>(
                json!({"task_id":"1","response_mode":"invalid"})
            )
            .is_err()
        );
    }

    #[test]
    fn compact_steps_page_past_empty_events_and_preserve_gaps() {
        let events = (5..=30)
            .map(|sequence| TaskEvent {
                sequence,
                kind: "item".into(),
                text: "raw event".into(),
                occurred_at: None,
                steps: if sequence % 3 == 0 {
                    Vec::new()
                } else {
                    vec![
                        ExecutionStep {
                            id: None,
                            state: ExecutionStepState::Completed,
                            title: "  abc\n测试\"".repeat(80),
                            kind: None,
                            detail: None,
                            exit_code: None,
                        };
                        2
                    ]
                },
            })
            .collect::<Vec<_>>();
        let mut after = 0;
        let mut seen = Vec::new();
        loop {
            let mut page = json!({});
            add_updates(&mut page, &events, after);
            assert_eq!(page["events_gap"], after == 0);
            assert!(page["updates"].to_string().len() <= 2048);
            assert!(!page.to_string().contains("raw event"));
            let updates = page["updates"].as_array().unwrap();
            assert!(updates.len() <= 8);
            for update in updates {
                assert_eq!(update["step_count"], 2);
                assert!(update["title"].as_str().unwrap().len() <= 160);
                seen.push(update["sequence"].as_u64().unwrap());
            }
            let next = page["next_after_sequence"].as_u64().unwrap() as u32;
            assert!(next > after);
            after = next;
            if page["has_more"] == false {
                break;
            }
        }
        assert_eq!(after, 30);
        assert_eq!(seen, (5..=30).filter(|i| i % 3 != 0).collect::<Vec<_>>());
        let mut page = json!({});
        add_updates(&mut page, &events, u32::MAX);
        assert_eq!(page["next_after_sequence"], u32::MAX);
        assert_eq!(page["updates"], json!([]));
    }

    #[test]
    fn compact_legacy_history_and_unconfirmed_cancellation_remain_explicit() {
        let mut task: TaskRecord = serde_json::from_value(json!({
            "id":"1","cli_id":"hermes","cwd":"/repo","prompt":"hidden","state":"interrupted",
            "created_at":"now","updated_at":"now","output":"partial","output_truncated":false,
            "events":[],"error":"check Hermes"
        }))
        .unwrap();
        let response = compact(&task, View::Cancel);
        assert_eq!(response["warning"], "hermes_stop_unconfirmed");
        assert_eq!(response["next"], "task_result");
        assert_eq!(response["permission"], Value::Null);
        assert_eq!(
            compact(&task, View::Result)["output_incomplete"],
            Value::Null
        );
        assert_eq!(compact(&task, View::Result)["error"], "check Hermes");
        task.state = TaskState::Cancelled;
        assert!(compact(&task, View::Cancel).get("warning").is_none());
        task.state = TaskState::Succeeded;
        task.output_source_truncated = Some(true);
        assert_eq!(compact(&task, View::Result)["output_incomplete"], true);
    }
}
