use super::{native_mode, sandbox_options};
use crate::{adapters::interaction::*, clis::ParsedOutput};
use pivor_core::*;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
use tokio::process::Command;

pub(in crate::adapters) fn interactive_command(
    command: &mut Command,
    config: &CliConfig,
) -> Result<(), ApiError> {
    let (network, roots) = sandbox_options(config);
    command
        .args(["app-server", "--stdio", "-c"])
        .arg(format!("sandbox_workspace_write.network_access={network}"))
        .arg("-c")
        .arg(format!(
            "sandbox_workspace_write.writable_roots={}",
            serde_json::to_string(roots).map_err(crate::internal)?
        ));
    Ok(())
}

pub(crate) struct Codex {
    config: CliConfig,
    cwd: PathBuf,
    thread: Option<String>,
    turn: Option<String>,
    input: Value,
    expected: u64,
    changes: HashMap<String, Value>,
}

impl Codex {
    pub(in crate::adapters) fn start(
        config: &CliConfig,
        request: &StartTaskRequest,
        cwd: &Path,
        session: Option<&str>,
    ) -> (Self, Value) {
        let mut input = json!({"cwd":cwd,"input":[{"type":"text","text":request.prompt}],"approvalPolicy":"untrusted","approvalsReviewer":"user"});
        if let Some(effort) = &request.reasoning_effort {
            input["effort"] = json!(effort)
        }
        if let Some(schema) = &request.output_schema {
            input["outputSchema"] = schema.clone()
        }
        if let Some(model) = &config.model {
            input["model"] = json!(model)
        }
        (
            Self {
                config: config.clone(),
                cwd: cwd.into(),
                thread: session.map(str::to_owned),
                turn: None,
                input,
                expected: 1,
                changes: HashMap::new(),
            },
            json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"pivor","version":env!("CARGO_PKG_VERSION")}}}),
        )
    }

    fn handshake(&mut self, frame: &Value, output: &mut ParsedOutput) -> Result<Action, ApiError> {
        let result = &frame["result"];
        if self.expected > 3 || frame["id"] != self.expected || !result.is_object() {
            return Err(protocol("Unexpected Codex response"));
        }
        self.expected += 1;
        match self.expected {
            2 => {
                let mut params = json!({"cwd":self.cwd,"approvalPolicy":"untrusted","approvalsReviewer":"user","sandbox":native_mode(self.config.permission)});
                if let Some(model) = &self.config.model {
                    params["model"] = json!(model);
                }
                let method = if let Some(thread) = &self.thread {
                    params["threadId"] = json!(thread);
                    "thread/resume"
                } else {
                    "thread/start"
                };
                Ok(Action::Send(
                    json!([{"method":"initialized"},{"id":2,"method":method,"params":params}]),
                ))
            }
            3 => {
                let id = required(&result["thread"]["id"])?;
                let sandbox = &result["sandbox"];
                let (network, roots) = sandbox_options(&self.config);
                let write = self.config.permission == PermissionMode::AllowEdits;
                if self.thread.as_deref().is_some_and(|t| t != id)
                    || result["cwd"] != json!(self.cwd)
                    || result["approvalPolicy"] != "untrusted"
                    || result["approvalsReviewer"] != "user"
                    || sandbox["networkAccess"] != network
                    || sandbox["type"] != if write { "workspaceWrite" } else { "readOnly" }
                    || (write && sandbox["writableRoots"] != json!(roots))
                {
                    return Err(protocol(
                        "Codex did not confirm the requested thread, directory and approval policy",
                    ));
                }
                self.thread = Some(id.into());
                output.set_session_id(Some(id));
                self.input["threadId"] = json!(id);
                Ok(Action::Send(
                    json!({"id":3,"method":"turn/start","params":self.input.take()}),
                ))
            }
            _ => {
                self.turn = Some(required(&result["turn"]["id"])?.into());
                Ok(Action::Started(None))
            }
        }
    }

    pub(in crate::adapters) fn cancel(&self) -> Option<Value> {
        Some(
            json!({"id":4,"method":"turn/interrupt","params":{"threadId":self.thread.as_ref()?,"turnId":self.turn.as_ref()?}}),
        )
    }

    pub(in crate::adapters) fn receive(
        &mut self,
        frame: &Value,
        output: &mut ParsedOutput,
    ) -> Result<Action, ApiError> {
        let Some(method) = frame["method"].as_str() else {
            return self.handshake(frame, output);
        };
        let p = &frame["params"];
        let same_thread = self.thread.as_ref().is_some_and(|id| p["threadId"] == *id);
        let same_turn = same_thread && self.turn.as_ref().is_some_and(|id| p["turnId"] == *id);
        if let Some(id) = frame.get("id") {
            if !matches!(
                method,
                "item/commandExecution/requestApproval" | "item/fileChange/requestApproval"
            ) {
                return Ok(unsupported(id));
            }
            if !same_turn {
                return Err(protocol("Codex approval belongs to another turn"));
            }
            let item = required(&p["itemId"])?;
            let deny = json!({"id":id,"result":{"decision":"decline"}});
            let Some((kind, detail)) = self.review(method, p, item) else {
                step(
                    output,
                    item,
                    "Approval outside task permissions",
                    ExecutionStepState::Failed,
                );
                return Ok(Action::Send(deny));
            };
            return Ok(Action::Request(NativeApproval {
                id: id.clone(),
                item: item.into(),
                kind,
                detail,
                deny,
                allow: json!({"id":id,"result":{"decision":"accept"}}),
            }));
        }
        if same_thread && method == "serverRequest/resolved" {
            return Ok(Action::Resolved(p["requestId"].clone()));
        }
        if same_thread
            && method == "turn/completed"
            && self.turn.as_ref().is_some_and(|t| p["turn"]["id"] == *t)
        {
            if p["turn"]["status"] != "completed" {
                output.report_failure(&p["turn"]["error"], "Codex did not complete the turn")
            }
            output.completed = true;
            return Ok(Action::Update);
        }
        if !same_turn || !matches!(method, "item/started" | "item/completed") {
            return Ok(Action::Ignore);
        }
        let item = &p["item"];
        let done = method == "item/completed";
        match item["type"].as_str() {
            Some("agentMessage") if done && item["phase"] != "commentary" => {
                output.replace_answer(required(&item["text"])?);
                Ok(Action::Update)
            }
            Some("commandExecution" | "fileChange") => {
                let id = required(&item["id"])?;
                if done {
                    self.changes.remove(id);
                } else if item["type"] == "fileChange"
                    && self.changes.len() < 4
                    && item["changes"].to_string().len() <= 16384
                {
                    self.changes.insert(id.into(), item["changes"].clone());
                }
                let state = match (done, item["status"].as_str()) {
                    (false, _) => ExecutionStepState::Running,
                    (true, Some("completed")) => ExecutionStepState::Completed,
                    (true, Some("declined" | "failed")) => ExecutionStepState::Failed,
                    _ => return Err(protocol("Invalid Codex item completion status")),
                };
                step(
                    output,
                    id,
                    if item["type"] == "fileChange" {
                        "File change"
                    } else {
                        "Command"
                    },
                    state,
                );
                Ok(if done {
                    Action::Finished(id.into())
                } else {
                    Action::Update
                })
            }
            _ => Ok(Action::Ignore),
        }
    }

    fn review(&self, method: &str, p: &Value, item: &str) -> Option<(ApprovalKind, String)> {
        if self.config.permission != PermissionMode::AllowEdits {
            return None;
        }
        if [
            "grantRoot",
            "additionalPermissions",
            "networkApprovalContext",
            "proposedNetworkPolicyAmendments",
            "reason",
            "approvalId",
        ]
        .iter()
        .any(|k| !p[*k].is_null())
            || p["environmentId"].as_str().is_some_and(|v| v != "local")
            || p["availableDecisions"]
                .as_array()
                .is_some_and(|ds| !ds.iter().any(|v| v == "accept"))
        {
            return None;
        }
        if method == "item/commandExecution/requestApproval" {
            if p["cwd"] != json!(self.cwd)
                || p["kind"] != "command"
                || p["environmentId"] != "local"
            {
                return None;
            }
            return Some((ApprovalKind::Command, p["command"].as_str()?.into()));
        }
        let changes = self.changes.get(item)?.as_array()?;
        if changes.is_empty()
            || !changes.iter().all(|c| {
                local_path(&self.cwd, &c["path"])
                    && c["kind"]["move_path"].is_null()
                    && c["kind"]["movePath"].is_null()
                    && c["diff"].is_string()
            })
        {
            return None;
        }
        Some((
            ApprovalKind::FileChange,
            serde_json::to_string_pretty(changes).ok()?,
        ))
    }
}
