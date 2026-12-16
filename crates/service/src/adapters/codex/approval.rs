use super::{
    display_command, execution_settings, file_change_summary, ingest_execution_settings,
    native_mode, sandbox_options,
};
use crate::{
    adapters::{execution_step, interaction::*},
    clis::{ParsedOutput, ResolvedSettings},
};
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
    early_turn_settings: Option<Box<(String, ResolvedSettings)>>,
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
                early_turn_settings: None,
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
                    || !same_directory(&self.cwd, &result["cwd"])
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
                ingest_execution_settings(output, result, &result["thread"]);
                self.input["threadId"] = json!(id);
                Ok(Action::Send(
                    json!({"id":3,"method":"turn/start","params":self.input.take()}),
                ))
            }
            _ => {
                let id = required(&result["turn"]["id"])?;
                self.turn = Some(id.into());
                if let Some(settings) = self.early_turn_settings.take()
                    && settings.0 == id
                {
                    let (_, settings) = *settings;
                    output.set_resolved_model(settings.model.as_deref());
                    output.set_resolved_reasoning_effort(settings.reasoning_effort.as_deref());
                }
                ingest_execution_settings(output, &result["turn"], result);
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
            let step_kind = if method == "item/commandExecution/requestApproval" {
                ExecutionStepKind::Command
            } else {
                ExecutionStepKind::FileChange
            };
            let Some((kind, detail)) = self.review(method, p, item) else {
                step(
                    output,
                    execution_step(
                        Some(item),
                        "Approval outside task permissions",
                        ExecutionStepState::Failed,
                        Some(step_kind),
                        None,
                    ),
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
            && self.expected == 3
            && method == "turn/started"
            && let Some(id) = p["turn"]["id"].as_str()
        {
            let (model, effort) = execution_settings(&p["turn"], p);
            if model.is_some() || effort.is_some() {
                self.early_turn_settings =
                    Some(Box::new((id.into(), ResolvedSettings::new(model, effort))));
            }
        }
        let turn_settings_match = same_turn
            || (same_thread
                && p["turnId"].is_null()
                && self.turn.as_ref().is_some_and(|id| p["turn"]["id"] == *id));
        let settings_changed =
            turn_settings_match && ingest_execution_settings(output, &p["turn"], p);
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
            return Ok(if settings_changed {
                Action::Update
            } else {
                Action::Ignore
            });
        }
        let item = &p["item"];
        let done = method == "item/completed";
        match item["type"].as_str() {
            Some("agentMessage") => {
                if done && item["phase"] != "commentary" {
                    output.replace_final_answer(required(&item["text"])?);
                }
                step(
                    output,
                    execution_step(
                        item["id"].as_str(),
                        "Generating response",
                        if done {
                            ExecutionStepState::Completed
                        } else {
                            ExecutionStepState::Running
                        },
                        Some(ExecutionStepKind::Message),
                        item["text"].as_str(),
                    ),
                );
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
                let exit_code = item["exitCode"].as_i64();
                let state = match (done, item["status"].as_str()) {
                    (false, _) => ExecutionStepState::Running,
                    (true, Some("completed")) if exit_code.is_some_and(|code| code != 0) => {
                        ExecutionStepState::Failed
                    }
                    (true, Some("completed")) => ExecutionStepState::Completed,
                    (true, Some("declined" | "failed")) => ExecutionStepState::Failed,
                    _ => return Err(protocol("Invalid Codex item completion status")),
                };
                let mut item_step = if item["type"] == "fileChange" {
                    let (title, detail) = file_change_summary(&item["changes"]);
                    execution_step(
                        Some(id),
                        title,
                        state,
                        Some(ExecutionStepKind::FileChange),
                        detail.as_deref(),
                    )
                } else {
                    let command = item["command"].as_str().map(display_command);
                    execution_step(
                        Some(id),
                        command.as_deref().unwrap_or("Command"),
                        state,
                        Some(ExecutionStepKind::Command),
                        None,
                    )
                };
                if item_step.kind == Some(ExecutionStepKind::Command) {
                    item_step.exit_code = exit_code.and_then(|code| i32::try_from(code).ok());
                }
                step(output, item_step);
                Ok(if done {
                    Action::Finished(id.into())
                } else {
                    Action::Update
                })
            }
            Some("mcpToolCall" | "webSearch") => {
                let state = if item["status"] == "failed" || !item["error"].is_null() {
                    ExecutionStepState::Failed
                } else if done {
                    ExecutionStepState::Completed
                } else {
                    ExecutionStepState::Running
                };
                let id = item["id"].as_str();
                let item_step = if item["type"] == "mcpToolCall" {
                    super::mcp_tool_step(id, item, state)
                } else {
                    execution_step(
                        id,
                        "Searching the web",
                        state,
                        Some(ExecutionStepKind::Search),
                        item["query"].as_str(),
                    )
                };
                step(output, item_step);
                Ok(Action::Update)
            }
            _ if settings_changed => Ok(Action::Update),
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
            if !same_directory(&self.cwd, &p["cwd"])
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_approval_item_kinds_and_native_command_exit_codes() {
        let config = Settings::default().clis.remove(0);
        let cwd = Path::new("/workspace");
        let request: StartTaskRequest =
            serde_json::from_value(json!({"cli_id":"codex","cwd":cwd,"prompt":"run"})).unwrap();
        let (mut codex, _) = Codex::start(&config, &request, cwd, Some("thread"));
        codex.turn = Some("turn".into());
        let mut output = ParsedOutput::default();
        for (item, kind, state, exit_code) in [
            (
                json!({"id":"command","type":"commandExecution","command":"cargo test","status":"completed","exitCode":101}),
                ExecutionStepKind::Command,
                ExecutionStepState::Failed,
                Some(101),
            ),
            (
                json!({"id":"unknown-code","type":"commandExecution","status":"completed"}),
                ExecutionStepKind::Command,
                ExecutionStepState::Completed,
                None,
            ),
            (
                json!({"id":"write","type":"fileChange","status":"completed","changes":[{"path":"src/lib.rs"}]}),
                ExecutionStepKind::FileChange,
                ExecutionStepState::Completed,
                None,
            ),
            (
                json!({"id":"mcp","type":"mcpToolCall","server":"local","tool":"lookup","status":"failed"}),
                ExecutionStepKind::McpTool,
                ExecutionStepState::Failed,
                None,
            ),
            (
                json!({"id":"search","type":"webSearch","query":"docs"}),
                ExecutionStepKind::Search,
                ExecutionStepState::Completed,
                None,
            ),
            (
                json!({"id":"progress","type":"agentMessage","phase":"commentary","text":"检查"}),
                ExecutionStepKind::Message,
                ExecutionStepState::Completed,
                None,
            ),
            (
                json!({"id":"answer","type":"agentMessage","phase":"final_answer","text":"完成"}),
                ExecutionStepKind::Message,
                ExecutionStepState::Completed,
                None,
            ),
        ] {
            codex.receive(&json!({"method":"item/completed","params":{"threadId":"thread","turnId":"turn","item":item}}), &mut output).unwrap();
            let step = output.steps.pop().unwrap();
            assert_eq!(step.kind, Some(kind));
            assert_eq!(step.state, state);
            assert_eq!(step.exit_code, exit_code);
        }
        assert_eq!(output.answer, "完成");
        assert_eq!(output.answer_span, Some(AnswerSpan { start: 0, end: 6 }));
    }

    #[test]
    fn captures_thread_settings_and_current_turn_updates() {
        let mut config = Settings::default().clis.remove(0);
        config.permission = PermissionMode::ReadOnly;
        let cwd = Path::new("/workspace");
        let request: StartTaskRequest =
            serde_json::from_value(json!({"cli_id":"codex","cwd":cwd,"prompt":"run"})).unwrap();
        for session in [None, Some("thread")] {
            let (mut codex, _) = Codex::start(&config, &request, cwd, session);
            let mut output = ParsedOutput::default();
            codex
                .receive(&json!({"id":1,"result":{}}), &mut output)
                .unwrap();
            codex
                .receive(
                    &json!({"id":2,"result":{
                        "cwd":cwd,"approvalPolicy":"untrusted","approvalsReviewer":"user",
                        "sandbox":{"type":"readOnly","networkAccess":false},
                        "model":"default", "thread":{"id":"thread","reasoningEffort":"low"}
                    }}),
                    &mut output,
                )
                .unwrap();
            assert_eq!(output.resolved_model.as_deref(), Some("default"));
            assert_eq!(output.resolved_reasoning_effort.as_deref(), Some("low"));
            codex
                .receive(
                    &json!({"method":"turn/started","params":{
                        "threadId":"thread","turn":{"id":"turn","effort":"medium"}
                    }}),
                    &mut output,
                )
                .unwrap();
            codex
                .receive(
                    &json!({"id":3,"result":{
                        "turn":{"id":"turn","model":"actual"}
                    }}),
                    &mut output,
                )
                .unwrap();
            assert_eq!(output.resolved_model.as_deref(), Some("actual"));
            assert_eq!(output.resolved_reasoning_effort.as_deref(), Some("medium"));
            for (thread, turn) in [("other", "turn"), ("thread", "old")] {
                let action = codex
                    .receive(
                        &json!({"method":"thread/tokenUsage/updated",
                            "params":{"threadId":thread,"turnId":turn,"effort":"invalid"}
                        }),
                        &mut output,
                    )
                    .unwrap();
                assert!(matches!(action, Action::Ignore));
            }
            let action = codex
                .receive(
                    &json!({"method":"thread/tokenUsage/updated",
                        "params":{"threadId":"thread","turnId":"turn","effort":"high"}
                    }),
                    &mut output,
                )
                .unwrap();
            assert!(matches!(action, Action::Update));
            assert_eq!(output.resolved_reasoning_effort.as_deref(), Some("high"));
        }
    }
}
