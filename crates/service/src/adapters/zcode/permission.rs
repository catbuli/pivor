use crate::adapters::interaction::{Action, NativeApproval, local_path, protocol};
use pivor_core::{ApiError, ApprovalKind};
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path, time::Duration};
use tokio::time::Instant;

const MAX_TOOL_CALLS: usize = 128;
const MAX_DETAIL_BYTES: usize = 16_384;
const MATCHED_FIELDS: [&str; 6] = [
    "requestId",
    "toolCallId",
    "toolName",
    "input",
    "reason",
    "riskLevel",
];

#[derive(Default)]
pub(super) struct ToolCalls {
    calls: HashMap<String, ToolCall>,
}

struct ToolCall {
    name: String,
    input: Value,
    scheduled: bool,
    started: bool,
    notice: Option<Value>,
    request: Option<PermissionRequest>,
}

struct PermissionRequest {
    id: Value,
    params: Value,
    notice_deadline: Instant,
    shown: bool,
    closed: bool,
}

impl PermissionRequest {
    fn awaiting_notice(&self) -> bool {
        !self.shown && !self.closed
    }
}

pub(super) fn deny(id: &Value) -> Value {
    json!({"id":id,"result":{"decision":"deny"}})
}

pub(super) fn identifier(value: &Value) -> Option<&str> {
    nonblank(value).filter(|text| text.len() <= 128 && !text.chars().any(char::is_control))
}

fn nonblank(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.trim().is_empty())
}

fn local_command(cwd: &Path, command: &str) -> bool {
    if cfg!(windows) || command.chars().any(char::is_control) {
        return false;
    }
    let mut words = command.split_ascii_whitespace();
    if !matches!(
        words.next(),
        Some("/usr/bin/touch" | "/bin/mkdir" | "/usr/bin/mkdir")
    ) {
        return false;
    }
    let mut targets = words.peekable();
    if targets.peek() == Some(&"--") {
        targets.next();
    }
    targets.peek().is_some()
        && targets.all(|target| {
            Path::new(target).is_absolute()
                && target
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-/".contains(&byte))
                && cwd.join(target) != cwd
                && local_file(cwd, &Value::String(target.into()))
        })
}

fn local_file(cwd: &Path, path: &Value) -> bool {
    if path
        .as_str()
        .is_none_or(|path| path.chars().any(char::is_control))
        || !local_path(cwd, path)
    {
        return false;
    }
    let path = cwd.join(path.as_str().unwrap_or_default());
    if let Ok(metadata) = path.symlink_metadata() {
        if !metadata.is_file() && !metadata.is_dir() {
            return false;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if metadata.is_file() && metadata.nlink() != 1 {
                return false;
            }
        }
    }
    true
}

fn local_tool(cwd: &Path, name: &str, input: &Value) -> Option<ApprovalKind> {
    let fields = input.as_object()?;
    let kind = match name {
        "Bash" => {
            let command = nonblank(&input["command"])?;
            nonblank(&input["description"])?;
            for (key, value) in fields {
                match key.as_str() {
                    "command" | "description" => {}
                    "timeout" if value.as_u64().is_some_and(|ms| (1..=600_000).contains(&ms)) => {}
                    "run_in_background" | "dangerouslyDisableSandbox" if value == false => {}
                    _ => return None,
                }
            }
            return local_command(cwd, command).then_some(ApprovalKind::Command);
        }
        "Write" if fields.len() == 2 && input["content"].is_string() => ApprovalKind::FileChange,
        "Edit"
            if fields.len() == 3 + usize::from(fields.contains_key("replace_all"))
                && nonblank(&input["old_string"]).is_some()
                && input["new_string"].is_string()
                && (!fields.contains_key("replace_all") || input["replace_all"].is_boolean()) =>
        {
            ApprovalKind::FileChange
        }
        _ => return None,
    };
    let path = Path::new(nonblank(&input["file_path"])?);
    (path != cwd && path.is_absolute() && local_file(cwd, &input["file_path"])).then_some(kind)
}

fn single_decision(options: &[Value], id: &str, decision: &str) -> bool {
    let mut candidates = options.iter().filter(|option| option["kind"] == id);
    let Some(option) = candidates.next() else {
        return false;
    };
    let response = option["response"].as_object();
    candidates.next().is_none()
        && option["optionId"] == id
        && nonblank(&option["name"]).is_some()
        && options
            .iter()
            .filter(|option| option["optionId"] == id)
            .count()
            == 1
        && response.is_some_and(|response| {
            response
                .get("decision")
                .is_some_and(|value| value == decision)
                && response
                    .iter()
                    .all(|(key, value)| key == "decision" || key == "reason" && value.is_string())
        })
}

fn describes_operation(params: &Value) -> bool {
    identifier(&params["requestId"]).is_some()
        && nonblank(&params["reason"]).is_some()
        && matches!(
            params["riskLevel"].as_str(),
            Some("low" | "medium" | "high" | "critical")
        )
        && params.as_object().is_some_and(|fields| {
            fields.keys().all(|key| {
                MATCHED_FIELDS.contains(&key.as_str())
                    || matches!(key.as_str(), "sessionId" | "turnId" | "options")
            })
        })
        && params["options"].as_array().is_some_and(|options| {
            single_decision(options, "allow_once", "allow")
                && single_decision(options, "deny", "deny")
        })
}

impl ToolCall {
    fn review(&mut self, cwd: &Path, item: &str) -> Action {
        let (Some(notice), Some(request)) = (&self.notice, &mut self.request) else {
            return Action::Ignore;
        };
        if !request.awaiting_notice() {
            return Action::Ignore;
        }
        if self.started
            || !MATCHED_FIELDS
                .iter()
                .all(|key| notice[*key] == request.params[*key])
            || notice.get("origin").is_some()
            || notice.get("childSessionId").is_some()
            || notice.get("background").is_some_and(|value| value != false)
        {
            request.closed = true;
            return Action::Send(deny(&request.id));
        }
        let Some(kind) = local_tool(cwd, &self.name, &self.input) else {
            request.closed = true;
            return Action::Send(deny(&request.id));
        };
        let reason = request.params["reason"].as_str().unwrap_or_default();
        let detail = format!(
            "{}\n{}\nWorkspace: {}\n{}",
            self.name,
            reason,
            cwd.display(),
            serde_json::to_string_pretty(&self.input).unwrap_or_default()
        );
        request.shown = true;
        Action::Request(NativeApproval {
            id: request.id.clone(),
            item: item.to_owned(),
            kind,
            detail,
            allow: json!({"id":request.id,"result":{"decision":"allow"}}),
            deny: deny(&request.id),
        })
    }
}

impl ToolCalls {
    pub(super) fn observe(
        &mut self,
        cwd: &Path,
        kind: &str,
        payload: &Value,
    ) -> Result<(), ApiError> {
        let (Some(item), Some(name)) = (
            identifier(&payload["toolCallId"]),
            payload["toolName"].as_str(),
        ) else {
            return Ok(());
        };
        if payload.get("source").is_some()
            || payload.get("parentToolCallId").is_some()
            || payload
                .get("background")
                .is_some_and(|value| value != false)
            || payload.get("childSessionId").is_some()
        {
            return Ok(());
        }
        let scheduled = kind == "scheduled";
        if let Some(tool) = self.calls.get_mut(item) {
            let same_input = payload.get("input").map_or_else(
                || {
                    payload["inputOmitted"] == true
                        && payload["inputRef"] == "model_stream"
                        && scheduled
                },
                |input| *input == tool.input,
            );
            if tool.name != name || !same_input || tool.started {
                return Err(protocol(
                    "ZCode changed the identity or input of an observed tool",
                ));
            }
            tool.scheduled |= scheduled;
        } else if self.calls.len() < MAX_TOOL_CALLS
            && let Some(input) = payload.get("input")
            && input.to_string().len() <= MAX_DETAIL_BYTES
            && local_tool(cwd, name, input).is_some()
        {
            self.calls.insert(
                item.to_owned(),
                ToolCall {
                    name: name.to_owned(),
                    input: input.clone(),
                    scheduled,
                    started: false,
                    notice: None,
                    request: None,
                },
            );
        }
        Ok(())
    }

    pub(super) fn permission(
        &mut self,
        cwd: &Path,
        id: &Value,
        params: &Value,
    ) -> Result<Action, ApiError> {
        let Some(item) = identifier(&params["toolCallId"]).filter(|_| describes_operation(params))
        else {
            return Ok(Action::Send(deny(id)));
        };
        for (other_item, tool) in &mut self.calls {
            if let Some(request) = &mut tool.request {
                if request.params == *params {
                    if request.closed || !request.shown && request.id != *id {
                        request.closed = true;
                        return Ok(Action::Send(deny(id)));
                    }
                    return Ok(Action::Ignore);
                }
                if request.id == *id
                    || request.params["requestId"] == params["requestId"]
                    || other_item == item
                {
                    return Err(protocol("ZCode changed a pending permission request"));
                }
            }
        }
        let Some(tool) = self.calls.get_mut(item).filter(|tool| {
            tool.scheduled
                && !tool.started
                && tool.name == params["toolName"]
                && tool.input == params["input"]
        }) else {
            return Ok(Action::Send(deny(id)));
        };
        tool.request = Some(PermissionRequest {
            id: id.clone(),
            params: params.clone(),
            notice_deadline: Instant::now() + Duration::from_secs(2),
            shown: false,
            closed: false,
        });
        Ok(tool.review(cwd, item))
    }

    pub(super) fn permission_notice(
        &mut self,
        cwd: &Path,
        payload: &Value,
    ) -> Result<Action, ApiError> {
        let Some(item) = identifier(&payload["toolCallId"]) else {
            return Ok(Action::Ignore);
        };
        let Some(tool) = self.calls.get_mut(item) else {
            return Ok(Action::Ignore);
        };
        if let Some(previous) = &tool.notice
            && previous != payload
        {
            return Err(protocol("ZCode changed a permission event"));
        }
        tool.notice = Some(payload.clone());
        Ok(tool.review(cwd, item))
    }

    pub(super) fn resolved(&mut self, payload: &Value) -> Action {
        let Some(request) = identifier(&payload["toolCallId"])
            .and_then(|item| self.calls.get_mut(item))
            .and_then(|tool| tool.request.as_mut())
            .filter(|request| request.params["requestId"] == payload["requestId"])
        else {
            return Action::Ignore;
        };
        request.closed = true;
        if payload["decision"] == "deny"
            && let Some(item) = payload["toolCallId"].as_str()
        {
            return Action::PermissionDenied(request.id.clone(), item.into());
        }
        Action::Resolved(request.id.clone())
    }

    pub(super) fn started(&mut self, item: &str) {
        if let Some(tool) = self.calls.get_mut(item) {
            tool.started = true;
        }
    }

    pub(super) fn finished(&mut self, item: &str) -> Option<&str> {
        self.calls.get_mut(item).map(|tool| {
            tool.started = true;
            if let Some(request) = &mut tool.request {
                request.closed = true;
            }
            tool.name.as_str()
        })
    }

    pub(super) fn still_local(&self, cwd: &Path, item: &str) -> bool {
        self.calls.get(item).is_some_and(|tool| {
            !tool.started
                && tool
                    .request
                    .as_ref()
                    .is_some_and(|request| request.shown && !request.closed)
                && local_tool(cwd, &tool.name, &tool.input).is_some()
        })
    }

    pub(super) fn unmatched_ids(&self) -> impl Iterator<Item = &Value> {
        self.calls
            .values()
            .filter_map(|tool| tool.request.as_ref())
            .filter(|request| request.awaiting_notice())
            .map(|request| &request.id)
    }

    pub(super) fn notice_deadline(&self) -> Option<Instant> {
        self.calls
            .values()
            .filter_map(|tool| tool.request.as_ref())
            .filter(|request| request.awaiting_notice())
            .map(|request| request.notice_deadline)
            .min()
    }

    pub(super) fn deny_unmatched(&mut self, now: Instant) -> Vec<Value> {
        self.calls
            .values_mut()
            .filter_map(|tool| tool.request.as_mut())
            .filter(|request| request.awaiting_notice() && request.notice_deadline <= now)
            .map(|request| {
                request.closed = true;
                deny(&request.id)
            })
            .collect()
    }
}
