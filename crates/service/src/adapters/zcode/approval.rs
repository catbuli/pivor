use super::{
    super::{
        ParsedOutput, PreparedCommand, ResolvedSettings,
        interaction::{Action, protocol, same_directory, step},
    },
    execution_steps, ingest_output,
    permission::{ToolCalls, deny, identifier},
};
use pivor_core::{ApiError, CliConfig, ExecutionStepKind, PermissionMode, StartTaskRequest};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tokio::process::Command;
use uuid::Uuid;

const OPEN: u64 = 1;
const SELECT_MODEL: u64 = 2;
const SUBSCRIBE: u64 = 3;
const SEND: u64 = 4;
const STOP: u64 = 5;
const CLOSE: u64 = 6;
const DELIVERY: &str = "desktop-continuous";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Opening,
    SelectingModel,
    Subscribing,
    Sending,
    Running,
    Draining,
    Stopping,
    Closing,
    Finished,
}

pub(crate) struct Zcode {
    cwd: PathBuf,
    workspace: Value,
    permission: PermissionMode,
    prompt: String,
    session: String,
    resume: bool,
    input_id: String,
    turn: Option<String>,
    seq: u64,
    phase: Phase,
    desired: ResolvedSettings,
    expected_model: Option<Value>,
    tools: ToolCalls,
}

pub(in crate::adapters) fn native_mode(permission: PermissionMode) -> &'static str {
    match permission {
        PermissionMode::ReadOnly => "plan",
        PermissionMode::AllowEdits => "build",
    }
}

pub(in crate::adapters) fn prepare_command(
    mut command: Command,
    config: &CliConfig,
    request: &StartTaskRequest,
    session: Option<&str>,
    cwd: &Path,
) -> PreparedCommand {
    let resolved_settings = if session.is_none() {
        ResolvedSettings {
            model: config.model.clone(),
            reasoning_effort: request.reasoning_effort.clone(),
        }
    } else {
        ResolvedSettings::default()
    };
    command
        .args([
            "app-server",
            "--stdio",
            "--surface",
            "terminal",
            "--no-color",
            "--cwd",
        ])
        .arg(cwd);
    PreparedCommand {
        command,
        temporary_file: None,
        resolved_settings,
    }
}

fn model_unavailable() -> ApiError {
    ApiError::new(
        "zcode_app_server_model_unavailable",
        "Enable an API key provider with an available model for ZCode app-server, or turn off human approval to use a personal Coding Plan in ZCode 0.18.4",
    )
}

fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"id":id,"method":method,"params":params})
}

fn result(id: &Value, payload: Value) -> Action {
    Action::Send(json!({"id":id,"result":payload}))
}

impl Zcode {
    pub(in crate::adapters) fn start(
        config: &CliConfig,
        task: &StartTaskRequest,
        cwd: &Path,
        session: Option<&str>,
        desired: ResolvedSettings,
    ) -> Result<(Self, Value), ApiError> {
        if session.is_none() && task.prompt.trim_start().starts_with('/') {
            return Err(ApiError::new(
                "invalid_request",
                "Use a text prompt for a new interactive ZCode session",
            ));
        }
        let state = Self {
            cwd: cwd.to_owned(),
            workspace: json!({"workspacePath":cwd,"workspaceKey":cwd}),
            permission: config.permission,
            prompt: task.prompt.clone(),
            session: session.map_or_else(|| format!("sess_{}", Uuid::new_v4()), str::to_owned),
            resume: session.is_some(),
            input_id: Uuid::new_v4().to_string(),
            turn: None,
            seq: 0,
            phase: Phase::Opening,
            desired,
            expected_model: None,
            tools: ToolCalls::default(),
        };
        let mut params = json!({
            "sessionId":state.session,
            "workspace":state.workspace,
            "additionalDirectories":[],
        });
        if config.permission == PermissionMode::ReadOnly {
            params["toolAllowlist"] = json!(["Read", "Glob", "Grep"]);
        }
        let method = if state.resume {
            "session/resume"
        } else {
            params["mode"] = json!(native_mode(config.permission));
            params["persistence"] = json!("immediate");
            params["titleGenerationEnabled"] = json!(false);
            "session/create"
        };
        Ok((state, request(OPEN, method, params)))
    }

    fn action_for_request(
        &mut self,
        id: &Value,
        method: &str,
        p: &Value,
    ) -> Result<Action, ApiError> {
        if identifier(id).is_none() || !id.as_str().unwrap_or_default().starts_with("server-") {
            return Err(protocol("Invalid ZCode server request ID"));
        }
        let session_matches = p["sessionId"] == self.session;
        match method {
            "session/requestRuntimePreferences"
                if session_matches
                    && matches!(
                        (self.phase, p["scope"].as_str()),
                        (Phase::Opening, Some("runtime-materialization"))
                            | (Phase::Sending | Phase::Running, Some("user-execution"))
                    ) =>
            {
                Ok(result(
                    id,
                    json!({
                        "additionalDirectories":[],
                        "nativeSearchEnhancementsEnabled":false,
                        "agentAlwaysBackgroundEnabled":false,
                        "askUserQuestionAutoResolutionEnabled":false,
                    }),
                ))
            }
            "session/readReplyLanguage" if session_matches => {
                Ok(result(id, json!({"language":null})))
            }
            "interaction/requestOfficialMcpAuthHeaders" => Ok(result(
                id,
                json!({"ok":false,"reason":"official_auth_unavailable"}),
            )),
            "interaction/requestUserInput" => Ok(result(id, json!({"action":"decline"}))),
            "interaction/requestPermission" => {
                if self.phase == Phase::Running
                    && self.permission == PermissionMode::AllowEdits
                    && session_matches
                    && self.turn.as_ref().is_some_and(|turn| p["turnId"] == *turn)
                {
                    self.tools.permission(&self.cwd, id, p)
                } else {
                    Ok(Action::Send(deny(id)))
                }
            }
            _ => Ok(Action::Send(json!({
                "id":id,"error":{"code":-32601,"message":"Unsupported request"}
            }))),
        }
    }

    pub(in crate::adapters) fn receive(
        &mut self,
        frame: &Value,
        output: &mut ParsedOutput,
    ) -> Result<Action, ApiError> {
        let p = &frame["params"];
        if let Some(method) = frame["method"].as_str() {
            if let Some(id) = frame.get("id") {
                return self.action_for_request(id, method, p);
            }
            if p["sessionId"] != self.session {
                return Ok(Action::Ignore);
            }
            return match method {
                "session/event" if matches!(self.phase, Phase::Sending | Phase::Running) => {
                    self.event(p, output)
                }
                "state.updated"
                    if matches!(self.phase, Phase::Running | Phase::Draining)
                        && matches!(
                            p["reason"].as_str(),
                            Some("prompt_completed" | "prompt_failed")
                        ) =>
                {
                    if self.phase != Phase::Draining && output.failure.is_none() {
                        output.report_failure(
                            &Value::Null,
                            "ZCode ended the prompt without a terminal turn event",
                        );
                    }
                    if p["reason"] == "prompt_failed"
                        && output.failure.is_none()
                        && !output.cancelled
                    {
                        output.report_failure(&Value::Null, "ZCode could not finish the prompt");
                    }
                    Ok(Action::Closing(self.close()))
                }
                _ => Ok(Action::Ignore),
            };
        }
        self.response(frame, output)
    }

    fn response(&mut self, frame: &Value, output: &mut ParsedOutput) -> Result<Action, ApiError> {
        let id = frame["id"].as_u64();
        let expected = match self.phase {
            Phase::Opening => OPEN,
            Phase::SelectingModel => SELECT_MODEL,
            Phase::Subscribing => SUBSCRIBE,
            Phase::Sending => SEND,
            Phase::Stopping => STOP,
            Phase::Closing => CLOSE,
            _ => return Err(protocol("Unexpected ZCode response")),
        };
        if matches!(self.phase, Phase::Stopping | Phase::Closing) && id.is_some_and(|id| id < STOP)
        {
            return Ok(Action::Ignore);
        }
        if id != Some(expected) || frame.get("result").is_some() == frame.get("error").is_some() {
            return Err(protocol("Unexpected ZCode response ID or payload"));
        }
        if let Some(error) = frame.get("error") {
            output.report_failure(error, "ZCode rejected the protocol request");
            output.completed = true;
            self.phase = Phase::Finished;
            return Ok(Action::Update);
        }
        let r = &frame["result"];
        match self.phase {
            Phase::Opening | Phase::SelectingModel => self.opened(r, output),
            Phase::Subscribing => self.subscribed(r),
            Phase::Sending => {
                let accepted = if self.resume {
                    r["commandId"] == self.input_id
                        && r["status"] == "accepted"
                        && r["result"]["type"] == "inputAccepted"
                        && r["result"]["delivery"] == "startNow"
                        && r["result"]["inputId"] == self.input_id
                } else {
                    r["sessionId"] == self.session && r["accepted"] == true
                };
                if !accepted {
                    output.report_failure(r, "ZCode did not accept the prompt");
                    return Ok(Action::Closing(self.close()));
                }
                self.phase = Phase::Running;
                Ok(Action::Started(None))
            }
            Phase::Stopping => {
                output.cancelled = true;
                Ok(Action::Closing(self.close()))
            }
            Phase::Closing if r["closed"] == true => {
                output.completed = true;
                self.phase = Phase::Finished;
                Ok(Action::Update)
            }
            _ => Err(protocol("ZCode did not confirm session closure")),
        }
    }

    fn opened(&mut self, r: &Value, output: &mut ParsedOutput) -> Result<Action, ApiError> {
        let session = &r["session"];
        let workspace = &session["workspace"];
        if r["protocol"]["name"] != "ZCode Protocol"
            || r["protocol"]["version"] != 1
            || session["sessionId"] != self.session
            || session["sessionKind"] != "interactive"
            || !same_directory(&self.cwd, &workspace["workspacePath"])
            || workspace.get("remoteSessionId").is_some()
            || workspace.get("workspaceIdentity").is_some()
            || workspace["workspaceKey"] != self.workspace["workspaceKey"]
            || !matches!(
                session["status"].as_str(),
                Some("idle" | "completed" | "error")
            )
            || !r["runtime"]["activeTurnId"].is_null()
            || r["projection"]["target"]["status"] == "active"
        {
            return Err(protocol(
                "ZCode did not open the requested idle local session",
            ));
        }
        let models = &r["settings"]["model"];
        let selection = &models["current"];
        let model = identifier(&selection["modelId"]).ok_or_else(model_unavailable)?;
        let provider = identifier(&selection["providerId"]).ok_or_else(model_unavailable)?;
        if provider.starts_with("account:") {
            return Err(model_unavailable());
        }
        if let Some(expected) = self.expected_model.take() {
            if selection["modelId"] != expected["modelId"]
                || selection["providerId"] != expected["providerId"]
                || selection["options"]["reasoningLevel"] != expected["options"]["reasoningLevel"]
            {
                return Err(protocol(
                    "ZCode did not select the requested model and reasoning level",
                ));
            }
        } else if self.desired.model.is_some() || self.desired.reasoning_effort.is_some() {
            let target = self.desired.model.as_deref().unwrap_or(model);
            let available = models["available"]
                .as_array()
                .and_then(|options| {
                    options.iter().find(|option| {
                        option["ref"]["providerId"] == provider
                            && option["ref"]["modelId"] == target
                    })
                })
                .ok_or_else(|| {
                    ApiError::new(
                        "unsupported_model_override",
                        format!("ZCode app-server does not offer {provider}/{target}"),
                    )
                })?;
            let effort = self
                .desired
                .reasoning_effort
                .as_deref()
                .or_else(|| identifier(&available["reasoning"]["defaultLevel"]));
            let mut selection = json!({"providerId":provider,"modelId":target});
            if let Some(effort) = effort {
                selection["options"] = json!({"reasoningLevel":effort});
            }
            self.expected_model = Some(selection.clone());
            self.phase = Phase::SelectingModel;
            return Ok(Action::Send(request(
                SELECT_MODEL,
                "session/setModel",
                json!({"sessionId":self.session,"model":selection,"persistAsWorkspaceLastUsed":false}),
            )));
        }
        output.set_resolved_model(Some(model));
        output.set_resolved_reasoning_effort(selection["options"]["reasoningLevel"].as_str());
        output.set_session_id(Some(&self.session));
        self.phase = Phase::Subscribing;
        Ok(Action::Send(request(
            SUBSCRIBE,
            "session/subscribe",
            json!({"sessionId":self.session,"deliveryKind":DELIVERY}),
        )))
    }

    fn subscribed(&mut self, r: &Value) -> Result<Action, ApiError> {
        if r["sessionId"] != self.session || !r["events"].as_array().is_some_and(Vec::is_empty) {
            return Err(protocol("Unexpected ZCode session subscription"));
        }
        self.seq = r["eventSeq"]
            .as_u64()
            .ok_or_else(|| protocol("Missing ZCode event sequence"))?;
        self.phase = Phase::Sending;
        Ok(Action::Send(if self.resume {
            self.command(
                SEND,
                &self.input_id,
                "sendText",
                json!({
                    "text":self.prompt, "requestedDelivery":"startNow", "mode":"build",
                    "planEnabled":self.permission == PermissionMode::ReadOnly,
                }),
            )
        } else {
            request(
                SEND,
                "session/send",
                json!({
                    "sessionId":self.session,"content":self.prompt,
                    "inputId":self.input_id,"queryId":self.input_id,
                }),
            )
        }))
    }

    fn event(&mut self, event: &Value, output: &mut ParsedOutput) -> Result<Action, ApiError> {
        if event["deliveryKind"] != DELIVERY {
            return Ok(Action::Ignore);
        }
        let seq = event["seq"]
            .as_u64()
            .ok_or_else(|| protocol("Invalid ZCode event sequence"))?;
        if seq <= self.seq {
            return Ok(Action::Ignore);
        }
        self.seq = seq;
        let p = &event["payload"];
        let kind = event["type"].as_str().unwrap_or_default();
        if kind == "turn.started" && p["inputId"] == self.input_id && p["queryId"] == self.input_id
        {
            let turn =
                identifier(&event["turnId"]).ok_or_else(|| protocol("Missing ZCode turn ID"))?;
            if self.turn.is_some()
                || self.resume
                    && (p["intent"]["mode"] != "build"
                        || p["intent"]["planEnabled"]
                            != (self.permission == PermissionMode::ReadOnly))
            {
                return Err(protocol("ZCode started a turn with unexpected permissions"));
            }
            self.turn = Some(turn.into());
            return Ok(Action::Update);
        }
        if !self
            .turn
            .as_ref()
            .is_some_and(|turn| event["turnId"] == *turn)
        {
            return Ok(Action::Ignore);
        }
        match kind {
            "permission.requested" if self.permission == PermissionMode::AllowEdits => {
                return self.tools.permission_notice(&self.cwd, p);
            }
            "permission.resolved" => return Ok(self.tools.resolved(p)),
            "model.streaming"
                if p["kind"] == "tool_call" && self.permission == PermissionMode::AllowEdits =>
            {
                self.tools.observe(&self.cwd, "tool_call", p)?;
                return Ok(Action::Ignore);
            }
            "tool.updated" => return self.tool_event(p, output),
            "turn.completed" | "turn.failed" if p["inputId"] == self.input_id => {
                if self.phase != Phase::Running {
                    return Err(protocol(
                        "ZCode ended a turn before acknowledging prompt admission",
                    ));
                }
                ingest_output(output, kind, event);
                if kind == "turn.failed" {
                    if output.failure.is_none() {
                        output.report_failure(&p["error"], "ZCode turn failed");
                    }
                } else {
                    match p["resultType"].as_str() {
                        Some("success") => {
                            let answer = p["response"]
                                .as_str()
                                .ok_or_else(|| protocol("ZCode completed without a response"))?;
                            output.replace_final_answer(answer);
                        }
                        Some("cancelled") => output.cancelled = true,
                        Some(
                            "error_max_turns"
                            | "error_max_budget"
                            | "error_during_execution"
                            | "error_max_tool_calls",
                        ) => {
                            output.report_failure(&p["resultType"], "ZCode turn did not complete");
                        }
                        _ => return Err(protocol("Unknown ZCode turn result")),
                    }
                }
                self.phase = Phase::Draining;
                return Ok(Action::Draining);
            }
            "model.streaming" if p["kind"] == "text_delta" || p["kind"] == "error" => {}
            "session.updated" => {}
            _ => return Ok(Action::Ignore),
        }
        let before = output.answer.len();
        let model_event = kind == "session.updated" && p["querySource"] == "main_turn";
        ingest_output(output, kind, event);
        for item in execution_steps(kind, event) {
            step(output, item);
        }
        Ok(
            if before != output.answer.len() || model_event || !output.steps.is_empty() {
                Action::Update
            } else {
                Action::Ignore
            },
        )
    }

    fn tool_event(&mut self, p: &Value, output: &mut ParsedOutput) -> Result<Action, ApiError> {
        let Some(id) = identifier(&p["toolCallId"]) else {
            return Ok(Action::Ignore);
        };
        if p["kind"] == "scheduled" && self.permission == PermissionMode::AllowEdits {
            self.tools.observe(&self.cwd, "scheduled", p)?;
        } else if p["kind"] == "started" {
            self.tools.started(id);
        }
        let finished = matches!(p["kind"].as_str(), Some("result" | "error"));
        let name = if finished {
            self.tools.finished(id)
        } else {
            None
        };
        let event = json!({"payload":{
            "toolCallId":id,
            "toolName":p["toolName"].as_str().or(name),
            "kind":p["kind"],
            "result":{"success":p["result"]["success"]},
        }});
        for mut item in execution_steps("tool.updated", &event) {
            if item.kind == Some(ExecutionStepKind::Command) {
                item.exit_code = p["result"]["perf"]["detail"]["command"]["exitCode"]
                    .as_i64()
                    .and_then(|code| i32::try_from(code).ok());
            }
            step(output, item);
        }
        Ok(if finished {
            Action::Finished(id.into())
        } else {
            Action::Update
        })
    }

    fn command(&self, id: u64, command_id: &str, kind: &str, payload: Value) -> Value {
        request(
            id,
            "v4/command",
            json!({
                "commandId":command_id, "clientId":"pivor", "sessionId":self.session,
                "type":kind, "payload":payload, "issuedAt":chrono::Utc::now().timestamp_millis(),
            }),
        )
    }

    fn close(&mut self) -> Value {
        self.phase = Phase::Closing;
        request(CLOSE, "session/close", json!({"sessionId":self.session}))
    }

    pub(in crate::adapters) fn cancel<'a>(
        &mut self,
        pending: impl Iterator<Item = &'a Value>,
    ) -> Option<Value> {
        if !matches!(
            self.phase,
            Phase::Sending | Phase::Running | Phase::Draining
        ) {
            return None;
        }
        self.phase = Phase::Stopping;
        let stop = if self.resume {
            self.command(STOP, &Uuid::new_v4().to_string(), "stop", json!({}))
        } else {
            request(STOP, "session/stop", json!({"sessionId":self.session}))
        };
        Some(Value::Array(
            std::iter::once(stop)
                .chain(pending.map(deny))
                .chain(self.tools.unmatched_ids().map(deny))
                .collect(),
        ))
    }

    pub(in crate::adapters) fn notice_deadline(&self) -> Option<tokio::time::Instant> {
        self.tools.notice_deadline()
    }

    pub(in crate::adapters) fn deny_unmatched(&mut self) -> Vec<Value> {
        self.tools.deny_unmatched(tokio::time::Instant::now())
    }

    pub(in crate::adapters) fn awaiting_stop(&self) -> bool {
        self.phase == Phase::Stopping
    }

    pub(in crate::adapters) fn cancel_close(&mut self) -> Option<Value> {
        self.awaiting_stop().then(|| self.close())
    }

    pub(in crate::adapters) fn still_local(&self, item: &str) -> bool {
        self.phase == Phase::Running && self.tools.still_local(&self.cwd, item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pivor_core::{CliId, Settings};

    #[test]
    fn approval_model_unavailable_guides_api_key_and_coding_plan() {
        let config = Settings::default()
            .clis
            .into_iter()
            .find(|cli| cli.id == CliId::Zcode)
            .unwrap();
        let cwd = Path::new("workspace");
        let task = serde_json::from_value(json!({"cwd":cwd,"prompt":"Review workspace"})).unwrap();
        for selection in [
            Value::Null,
            json!({"providerId":"deepseek"}),
            json!({"modelId":"deepseek-v4-flash"}),
            json!({"providerId":"account:bigmodel-individual-coding-plan","modelId":"GLM-5.4"}),
        ] {
            let (mut zcode, open) =
                Zcode::start(&config, &task, cwd, None, ResolvedSettings::default()).unwrap();
            let response = json!({"id":open["id"],"result":{
                "protocol":{"name":"ZCode Protocol","version":1},
                "session":{"sessionId":open["params"]["sessionId"],"sessionKind":"interactive",
                    "workspace":open["params"]["workspace"],"status":"idle"},
                "settings":{"model":{"current":selection}}
            }});
            let Err(error) = zcode.receive(&response, &mut ParsedOutput::default()) else {
                panic!("unexpected acceptance for {selection}");
            };
            assert_eq!(
                error.code, "zcode_app_server_model_unavailable",
                "{selection}"
            );
            assert_eq!(
                error.message,
                "Enable an API key provider with an available model for ZCode app-server, or turn off human approval to use a personal Coding Plan in ZCode 0.18.4"
            );
        }
    }
}
