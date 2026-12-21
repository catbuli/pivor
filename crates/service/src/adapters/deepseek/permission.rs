use crate::adapters::{ParsedOutput, execution_step, interaction::*};
use pivor_core::*;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path, PathBuf},
};

const MAX_PENDING_TOOLS: usize = 128;
const MAX_TOOL_CALLS: usize = 4096;
const MAX_APPROVAL_BYTES: usize = 16 * 1024;

pub(super) struct Permissions {
    cwd: PathBuf,
    canonical_cwd: PathBuf,
    mode: PermissionMode,
    tools: HashMap<String, PendingTool>,
    seen: HashSet<String>,
}

struct PendingTool {
    title: &'static str,
    kind: ApprovalKind,
    path: Value,
    requested: bool,
    detail: Option<String>,
}

impl Permissions {
    pub(super) fn new(cwd: &Path, mode: PermissionMode) -> Result<Self, ApiError> {
        Ok(Self {
            cwd: cwd.into(),
            canonical_cwd: cwd
                .canonicalize()
                .map_err(|_| protocol("Could not resolve the Harness task workspace"))?,
            mode,
            tools: HashMap::new(),
            seen: HashSet::new(),
        })
    }

    pub(super) fn still_local(&self, item: &str) -> bool {
        self.tools
            .get(item)
            .is_some_and(|tool| self.path_is_local(&tool.path))
    }

    fn path_is_local(&self, path: &Value) -> bool {
        let Some(text) = path.as_str().filter(|text| {
            !text.is_empty()
                && *text == text.trim()
                && !text.chars().any(char::is_control)
                && Path::new(text).is_absolute()
        }) else {
            return false;
        };
        if cfg!(windows)
            && Path::new(text).components().any(|part| {
                matches!(part, Component::Normal(name) if {
                    let name = name.to_string_lossy();
                    name.contains(':') || name.ends_with(['.', ' '])
                })
            })
        {
            return false;
        }
        self.cwd
            .canonicalize()
            .is_ok_and(|cwd| cwd == self.canonical_cwd)
            && (local_path(&self.cwd, path) || local_path(&self.canonical_cwd, path))
    }

    pub(super) fn update(
        &mut self,
        update: &Value,
        output: &mut ParsedOutput,
    ) -> Result<Action, ApiError> {
        let id = required(&update["toolCallId"])?;
        if id.len() > 128 || id.chars().any(char::is_control) {
            return Err(protocol("Invalid Harness tool call ID"));
        }
        let start = update["sessionUpdate"] == "tool_call";
        let state = match update["status"].as_str() {
            Some("completed") => ExecutionStepState::Completed,
            Some("failed") => ExecutionStepState::Failed,
            _ => ExecutionStepState::Running,
        };
        if start && (self.seen.len() >= MAX_TOOL_CALLS || !self.seen.insert(id.to_owned())) {
            return Err(protocol("Duplicate or excessive Harness tool calls"));
        }
        if !start
            && let Some(tool) = self.tools.get(id)
            && (update.get("rawInput").is_some()
                || update.get("title").is_some_and(|title| title != tool.title)
                || update.get("kind").is_some_and(|kind| kind != "other"))
        {
            return Err(protocol(
                "Harness changed the input or identity of an active tool",
            ));
        }
        let completed = if state != ExecutionStepState::Running {
            self.tools.remove(id)
        } else {
            None
        };
        if start
            && update["kind"] == "other"
            && update["status"] == "in_progress"
            && self.mode == PermissionMode::AllowEdits
            && let Some(tool) = PendingTool::from_update(update)
            && self.path_is_local(&tool.path)
        {
            if self.tools.len() >= MAX_PENDING_TOOLS {
                return Err(protocol("Too many active Harness tools"));
            }
            self.tools.insert(id.to_owned(), tool);
        }
        let title = completed
            .as_ref()
            .or_else(|| self.tools.get(id))
            .map(|tool| tool.title)
            .unwrap_or_else(|| tool_title(update["title"].as_str()));
        let kind = match title {
            "write" | "edit" => ExecutionStepKind::FileChange,
            "bash" | "pwsh" => ExecutionStepKind::Command,
            "read" => ExecutionStepKind::FileRead,
            "grep" | "glob" => ExecutionStepKind::Search,
            _ => ExecutionStepKind::Tool,
        };
        let mut operation = execution_step(Some(id), title, state, Some(kind), None);
        operation.exit_code = update["rawOutput"]["exit_code"]
            .as_i64()
            .and_then(|code| code.try_into().ok());
        step(output, operation);
        Ok(if state == ExecutionStepState::Running {
            Action::Update
        } else {
            Action::Finished(id.to_owned())
        })
    }

    pub(super) fn review(&mut self, id: &Value, params: &Value) -> Action {
        let options = params["options"].as_array().map_or(&[][..], Vec::as_slice);
        let select = |option: &str| json!({"jsonrpc":"2.0","id":id,"result":{"outcome":{"outcome":"selected","optionId":option}}});
        let Some(reject) =
            single_option(options, "reject_once").filter(|option| option.len() <= 256)
        else {
            return Action::Send(acp_cancelled(id));
        };
        let deny = select(reject);
        let tool_call = &params["toolCall"];
        let Some(item) = tool_call["toolCallId"]
            .as_str()
            .filter(|_| tool_call.as_object().is_some_and(|tool| tool.len() == 1))
        else {
            return Action::Send(deny);
        };
        if !self.still_local(item) {
            return Action::Send(deny);
        }
        let Some(tool) = self.tools.get_mut(item).filter(|tool| !tool.requested) else {
            return Action::Send(deny);
        };
        tool.requested = true;
        let Some(allow) = single_option(options, "allow_once").filter(|option| option.len() <= 256)
        else {
            return Action::Send(deny);
        };
        let Some(detail) = tool.detail.take() else {
            return Action::Send(deny);
        };
        Action::Request(NativeApproval {
            id: id.clone(),
            item: item.to_owned(),
            kind: tool.kind.clone(),
            detail,
            allow: select(allow),
            deny,
        })
    }
}

impl PendingTool {
    fn from_update(update: &Value) -> Option<Self> {
        let input = &update["rawInput"];
        if input["sandbox_permissions"] != "workspace-write"
            || input["justification"].as_str()?.trim().is_empty()
        {
            return None;
        }
        let (title, kind, path_key, fields): (_, _, _, &[_]) = match update["title"].as_str()? {
            "write" if input["content"].is_string() => (
                "write",
                ApprovalKind::FileChange,
                "file_path",
                &["file_path", "content"],
            ),
            "edit"
                if required(&input["old_string"]).is_ok()
                    && input["new_string"].is_string()
                    && input.get("replace_all").is_none_or(Value::is_boolean) =>
            {
                (
                    "edit",
                    ApprovalKind::FileChange,
                    "file_path",
                    &["file_path", "old_string", "new_string", "replace_all"],
                )
            }
            tool @ ("bash" | "pwsh")
                if required(&input["command"]).is_ok()
                    && input
                        .get("description")
                        .map_or(tool == "bash", |description| required(description).is_ok())
                    && input.get("timeoutMs").is_none_or(|value| {
                        value.as_f64().is_some_and(|timeout| timeout > 0.0)
                    })
                    && input
                        .get("run_in_background")
                        .is_none_or(|value| value == false) =>
            {
                let title = if tool == "bash" { "bash" } else { "pwsh" };
                (
                    title,
                    ApprovalKind::Command,
                    "workdir",
                    &[
                        "command",
                        "description",
                        "workdir",
                        "timeoutMs",
                        "run_in_background",
                    ],
                )
            }
            _ => return None,
        };
        let fields_valid = input.as_object()?.iter().all(|(key, value)| {
            (fields.contains(&key.as_str())
                || matches!(key.as_str(), "sandbox_permissions" | "justification"))
                && value
                    .as_str()
                    .is_none_or(|text| text.len() <= MAX_APPROVAL_BYTES)
        });
        if !fields_valid {
            return None;
        }
        let path = input[path_key].as_str()?;
        let absolute = Path::new(path);
        if path != path.trim() || !absolute.is_absolute() || path.chars().any(char::is_control) {
            return None;
        }
        let path = json!(absolute.components().collect::<PathBuf>().to_str()?);
        let mut arguments = input.clone();
        arguments[path_key] = path.clone();
        let arguments = serde_json::to_string_pretty(&arguments).ok()?;
        let detail = format!("DeepSeek {title}\n{arguments}");
        (detail.len() <= MAX_APPROVAL_BYTES).then_some(Self {
            title,
            kind,
            path,
            requested: false,
            detail: Some(detail),
        })
    }
}

fn tool_title(title: Option<&str>) -> &'static str {
    match title {
        Some("write") => "write",
        Some("edit") => "edit",
        Some("bash") => "bash",
        Some("pwsh") => "pwsh",
        Some("read") => "read",
        Some("grep") => "grep",
        Some("glob") => "glob",
        _ => "Tool",
    }
}
