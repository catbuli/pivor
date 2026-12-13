use crate::{adapters::interaction::*, clis::ParsedOutput};
use pivor_core::*;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
};
use tokio::process::Command;

pub(in crate::adapters) fn interactive_command(command: &mut Command) {
    command.args(["acp", "--stdio", "--sandbox"]);
}

pub(in crate::adapters) fn approval_mode(permission: PermissionMode) -> &'static str {
    match permission {
        PermissionMode::ReadOnly => "plan",
        PermissionMode::AllowEdits => "default",
    }
}

pub(crate) struct Antigravity {
    cwd: PathBuf,
    session: Option<String>,
    mode: &'static str,
    expected: u64,
    prompting: bool,
    requests: VecDeque<(&'static str, Value)>,
}

fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
}

impl Antigravity {
    pub(in crate::adapters) fn start(
        config: &CliConfig,
        task: &StartTaskRequest,
        cwd: &Path,
        session: Option<&str>,
    ) -> (Self, Value) {
        let mode = approval_mode(config.permission);
        let mut requests = VecDeque::new();
        requests.push_back(("session/set_mode", json!({"modeId":mode})));
        if let Some(model) = &config.model {
            requests.push_back((
                "session/set_config_option",
                json!({"configId":"model","value":model}),
            ));
        }
        if let Some(effort) = &task.reasoning_effort {
            requests.push_back((
                "session/set_config_option",
                json!({"configId":"thought_level","value":effort}),
            ));
        }
        requests.push_back((
            "session/prompt",
            json!({"prompt":[{"type":"text","text":task.prompt}]}),
        ));
        (
            Self {
                cwd: cwd.into(),
                session: session.map(str::to_owned),
                mode,
                expected: 1,
                prompting: false,
                requests,
            },
            request(
                1,
                "initialize",
                json!({"protocolVersion":1,"clientCapabilities":{},"clientInfo":{"name":"pivor","version":env!("CARGO_PKG_VERSION")}}),
            ),
        )
    }

    fn cancelled(id: &Value) -> Value {
        json!({"jsonrpc":"2.0","id":id,"result":{"outcome":{"outcome":"cancelled"}}})
    }

    pub(in crate::adapters) fn cancel<'a>(
        &self,
        pending: impl Iterator<Item = &'a Value>,
    ) -> Option<Value> {
        let mut frames = vec![
            json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":self.session.as_ref()?}}),
        ];
        frames.extend(pending.map(Self::cancelled));
        Some(Value::Array(frames))
    }

    fn response(&mut self, f: &Value, output: &mut ParsedOutput) -> Result<Action, ApiError> {
        let result = &f["result"];
        if f["id"] != self.expected || !result.is_object() {
            return Err(protocol("Unexpected ACP response"));
        }
        self.expected += 1;
        if self.expected == 2 {
            if result["protocolVersion"] != 1 {
                return Err(protocol("Unsupported ACP version"));
            }
            let mut params = json!({"cwd":self.cwd,"mcpServers":[]});
            let method = if let Some(session) = &self.session {
                params["sessionId"] = json!(session);
                if result["agentCapabilities"]["loadSession"] == true {
                    "session/load"
                } else {
                    return Err(protocol("ACP session resume unavailable"));
                }
            } else {
                "session/new"
            };
            return Ok(Action::Send(request(2, method, params)));
        }
        if self.expected == 3 {
            if let Some(id) = &self.session {
                if !result["sessionId"].is_null() && result["sessionId"] != *id {
                    return Err(protocol("ACP session mismatch"));
                }
            } else {
                self.session = Some(required(&result["sessionId"])?.into())
            }
            output.set_session_id(self.session.as_deref());
        }
        if let Some((method, mut params)) = self.requests.pop_front() {
            self.prompting = method == "session/prompt";
            params["sessionId"] = json!(self.session);
            let frame = request(self.expected, method, params);
            return Ok(if self.prompting {
                Action::Started(Some(frame))
            } else {
                Action::Send(frame)
            });
        }
        output.completed = true;
        if result["stopReason"] != "end_turn" {
            output.report_failure(
                &result["stopReason"],
                "Antigravity did not complete the turn",
            )
        }
        Ok(Action::Update)
    }

    pub(in crate::adapters) fn receive(
        &mut self,
        f: &Value,
        output: &mut ParsedOutput,
    ) -> Result<Action, ApiError> {
        let Some(method) = f["method"].as_str() else {
            return self.response(f, output);
        };
        let p = &f["params"];
        let same_session = self.prompting
            && self
                .session
                .as_ref()
                .is_some_and(|id| p["sessionId"] == *id);
        if let Some(id) = f.get("id") {
            if method != "session/request_permission" {
                return Ok(unsupported(id));
            }
            if !same_session {
                return Err(protocol("Unexpected ACP permission request"));
            }
            let tool = &p["toolCall"];
            let item = required(&tool["toolCallId"])?;
            let options = p["options"]
                .as_array()
                .ok_or_else(|| protocol("Missing ACP options"))?;
            let selected = |option: &str| json!({"jsonrpc":"2.0","id":id,"result":{"outcome":{"outcome":"selected","optionId":option}}});
            let Some(reject) = single_option(options, "reject_once") else {
                return Ok(Action::Send(Self::cancelled(id)));
            };
            let deny = selected(reject);
            if let Some((kind, detail)) = self.review(tool)
                && let Some(allow) = single_option(options, "allow_once")
            {
                return Ok(Action::Request(NativeApproval {
                    id: id.clone(),
                    item: item.into(),
                    kind,
                    detail,
                    allow: selected(allow),
                    deny,
                }));
            }
            step(
                output,
                item,
                "Approval outside task permissions",
                ExecutionStepState::Failed,
            );
            return Ok(Action::Send(deny));
        }
        if !same_session || method != "session/update" {
            return Ok(Action::Ignore);
        }
        let u = &p["update"];
        match u["sessionUpdate"].as_str() {
            Some("agent_message_chunk") if u["content"]["type"] == "text" => {
                if let Some(text) = u["content"]["text"].as_str() {
                    output.append_delta(text)
                }
                Ok(Action::Update)
            }
            Some("current_mode_update") if u["currentModeId"] != self.mode => {
                Err(protocol("Antigravity changed its permission mode"))
            }
            Some("tool_call" | "tool_call_update") => {
                let id = required(&u["toolCallId"])?;
                let state = match u["status"].as_str() {
                    Some("completed")
                        if u["rawOutput"]["exit_code"]
                            .as_i64()
                            .is_some_and(|code| code != 0) =>
                    {
                        ExecutionStepState::Failed
                    }
                    Some("completed") => ExecutionStepState::Completed,
                    Some("failed") => ExecutionStepState::Failed,
                    _ => ExecutionStepState::Running,
                };
                step(
                    output,
                    id,
                    match u["kind"].as_str() {
                        Some("edit") => "File change",
                        Some("execute") => "Command",
                        _ => "Tool",
                    },
                    state,
                );
                Ok(if state == ExecutionStepState::Running {
                    Action::Update
                } else {
                    Action::Finished(id.into())
                })
            }
            _ => Ok(Action::Ignore),
        }
    }

    fn review(&self, tool: &Value) -> Option<(ApprovalKind, String)> {
        if self.mode != "default" {
            return None;
        }
        let args = &tool["rawInput"];
        if !tool["args"].is_null() && tool["args"] != *args {
            return None;
        }
        match (tool["kind"].as_str()?, tool["name"].as_str()?) {
            ("execute", "run_command") => {
                if !args.as_object()?.keys().all(|k| {
                    matches!(
                        k.as_str(),
                        "CommandLine"
                            | "Cwd"
                            | "WaitMsBeforeAsync"
                            | "toolSummary"
                            | "BypassSandbox"
                    )
                }) || (!args["BypassSandbox"].is_null() && args["BypassSandbox"] != false)
                    || (!args["Cwd"].is_null() && args["Cwd"] != json!(self.cwd))
                {
                    return None;
                }
                Some((ApprovalKind::Command, args["CommandLine"].as_str()?.into()))
            }
            (
                "edit",
                "write_file" | "replace_file_content" | "multi_replace_file_content" | "edit_file",
            ) => {
                let diffs = tool["content"].as_array()?;
                let path = args.get("Path").or_else(|| args.get("TargetFile"))?;
                if !local_path(&self.cwd, path)
                    || diffs.is_empty()
                    || !diffs.iter().all(|d| {
                        d["type"] == "diff" && d["path"] == *path && d["newText"].is_string()
                    })
                    || !tool["locations"]
                        .as_array()?
                        .iter()
                        .all(|l| l["path"] == *path)
                {
                    return None;
                }
                Some((
                    ApprovalKind::FileChange,
                    serde_json::to_string_pretty(diffs).ok()?,
                ))
            }
            _ => None,
        }
    }
}

fn single_option<'a>(options: &'a [Value], kind: &str) -> Option<&'a str> {
    let mut matching = options.iter().filter(|o| o["kind"] == kind);
    let id = matching.next()?["optionId"].as_str()?;
    if id.trim().is_empty()
        || matching.next().is_some()
        || options.iter().filter(|o| o["optionId"] == id).count() != 1
    {
        return None;
    }
    Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unambiguous_single_use_options_can_be_selected() {
        let once = json!({"kind":"allow_once","optionId":"opaque-42"});
        let refuse = json!({"kind":"reject_once","optionId":"opaque-17"});
        let always = json!({"kind":"allow_always","optionId":"allow"});
        let options = [once.clone(), refuse, always.clone()];
        assert_eq!(single_option(&options, "allow_once"), Some("opaque-42"));
        assert_eq!(single_option(&options, "reject_once"), Some("opaque-17"));
        assert_eq!(single_option(&[always], "allow_once"), None);
        for other in [
            json!({"kind":"allow_always","optionId":"opaque-42"}),
            json!({"kind":"allow_once","optionId":"other"}),
        ] {
            assert_eq!(single_option(&[once.clone(), other], "allow_once"), None);
        }
    }
}
