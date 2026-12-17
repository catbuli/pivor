use super::{model::parse_config_options, permission::Permissions};
use crate::{
    adapters::interaction::*,
    clis::{ParsedOutput, ResolvedSettings},
};
use pivor_core::*;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Initializing,
    OpeningSession,
    SelectingModel,
    SelectingEffort,
    Prompting,
    Closing,
    Finished,
}

pub(super) fn rpc_failure(code: Option<i64>) -> TaskFailure {
    let (category, message) = match code {
        Some(-32000) => (
            TaskFailureCategory::Authentication,
            "Harness ACP requires authentication",
        ),
        Some(-32002) => (
            TaskFailureCategory::Protocol,
            "Harness ACP could not find the requested resource",
        ),
        Some(-32601) => (
            TaskFailureCategory::Protocol,
            "Harness ACP does not support the requested method",
        ),
        Some(-32602) => (
            TaskFailureCategory::Protocol,
            "Harness ACP rejected the request parameters",
        ),
        Some(-32603) => (
            TaskFailureCategory::Protocol,
            "Harness ACP reported an internal error",
        ),
        _ => (
            TaskFailureCategory::Protocol,
            "Harness rejected the ACP request",
        ),
    };
    TaskFailure {
        source: TaskFailureSource::Cli,
        category,
        message: message.into(),
        http_status: None,
        code: code.map(|code| code.to_string()),
    }
}

pub(crate) struct Deepseek {
    phase: Phase,
    expected: u64,
    cwd: PathBuf,
    session: Option<String>,
    desired: ResolvedSettings,
    prompt: String,
    permissions: Permissions,
    reverse_ids: HashSet<String>,
    cancelling: bool,
}

impl Deepseek {
    pub(in crate::adapters) fn start(
        config: &CliConfig,
        task: &StartTaskRequest,
        cwd: &Path,
        session: Option<&str>,
        desired: ResolvedSettings,
    ) -> Result<(Self, Value), ApiError> {
        Ok((
            Self {
                phase: Phase::Initializing,
                expected: 1,
                cwd: cwd.into(),
                session: session.map(str::to_owned),
                desired,
                prompt: task.prompt.clone(),
                permissions: Permissions::new(cwd, config.permission)?,
                reverse_ids: HashSet::new(),
                cancelling: false,
            },
            acp_request(
                1,
                "initialize",
                json!({"protocolVersion":1,"clientCapabilities":{},"clientInfo":{"name":"pivor","version":env!("CARGO_PKG_VERSION")}}),
            ),
        ))
    }

    fn request(&mut self, phase: Phase, method: &str, params: Value) -> Value {
        self.phase = phase;
        self.expected += 1;
        acp_request(self.expected, method, params)
    }

    fn close_frame(&mut self) -> Value {
        self.request(
            Phase::Closing,
            "session/close",
            json!({"sessionId":self.session}),
        )
    }

    fn cancel_notification(&self) -> Value {
        json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":self.session}})
    }

    pub(in crate::adapters) fn cancel<'a>(
        &mut self,
        pending: impl Iterator<Item = &'a Value>,
    ) -> Option<Value> {
        self.cancelling = true;
        match self.phase {
            Phase::SelectingModel | Phase::SelectingEffort | Phase::Prompting => {
                let mut frames = vec![self.cancel_notification()];
                frames.extend(pending.map(acp_cancelled));
                if self.phase != Phase::Prompting {
                    frames.push(self.close_frame());
                }
                Some(Value::Array(frames))
            }
            Phase::Closing => Some(Value::Array(pending.map(acp_cancelled).collect())),
            _ => None,
        }
    }

    pub(in crate::adapters) fn cancel_close(&mut self) -> Option<Value> {
        (self.phase == Phase::Prompting).then(|| self.close_frame())
    }

    pub(in crate::adapters) fn awaiting_prompt_response(&self) -> bool {
        self.phase == Phase::Prompting
    }

    pub(in crate::adapters) fn still_local(&self, item: &str) -> bool {
        self.permissions.still_local(item)
    }

    fn finish(&mut self, output: &mut ParsedOutput) -> Action {
        self.phase = Phase::Finished;
        output.completed = true;
        Action::Update
    }

    fn record_open_session(
        &mut self,
        result: &Value,
        output: &mut ParsedOutput,
    ) -> Result<(), ApiError> {
        if let Some(id) = &self.session {
            if result.get("sessionId").is_some_and(|value| value != id) {
                return Err(protocol("Harness resumed a different ACP session"));
            }
        } else {
            self.session = Some(required(&result["sessionId"])?.to_owned());
        }
        output.set_session_id(self.session.as_deref());
        Ok(())
    }

    fn config_update(
        value: &Value,
        output: &mut ParsedOutput,
    ) -> Result<super::model::AcpCatalog, ApiError> {
        let config = parse_config_options(value).map_err(|error| protocol(&error.message))?;
        let options = value["configOptions"]
            .as_array()
            .ok_or_else(|| protocol("Missing Harness ACP config options"))?;
        for id in ["model", "reasoning_effort"] {
            let mut matching = options.iter().filter(|option| option["id"] == id);
            if let Some(option) = matching.next() {
                if option["type"] != "select" || matching.next().is_some() {
                    return Err(protocol("Invalid or duplicate Harness ACP config option"));
                }
                if id == "reasoning_effort"
                    && !option["currentValue"].as_str().is_some_and(|current| {
                        option["options"].as_array().is_some_and(|choices| {
                            choices.iter().any(|choice| choice["value"] == current)
                        })
                    })
                {
                    return Err(protocol("Invalid current Harness reasoning effort"));
                }
            }
        }
        let catalog = &config.catalog;
        let current = catalog
            .models
            .iter()
            .find(|model| Some(&model.id) == catalog.default_model.as_ref())
            .ok_or_else(|| protocol("Missing current Harness ACP model"))?;
        output.set_resolved_model(Some(&current.id));
        output
            .resolved_reasoning_effort
            .clone_from(&current.default_reasoning_effort);
        Ok(config)
    }

    fn verify_selection(&self, output: &ParsedOutput) -> Result<(), ApiError> {
        if self.desired.model.is_some() && self.desired.model != output.resolved_model {
            return Err(protocol("Harness did not select the requested model"));
        }
        if self.desired.reasoning_effort.is_some()
            && self.desired.reasoning_effort != output.resolved_reasoning_effort
        {
            return Err(protocol(
                "Harness did not select the requested reasoning effort",
            ));
        }
        Ok(())
    }

    fn select_config(
        &mut self,
        result: &Value,
        output: &mut ParsedOutput,
    ) -> Result<Action, ApiError> {
        let config = Self::config_update(result, output)?;
        if self.phase == Phase::OpeningSession
            && let Some(model) = &self.desired.model
            && output.resolved_model.as_ref() != Some(model)
        {
            let selector = config
                .selectors
                .get(model)
                .ok_or_else(|| protocol("Harness did not advertise the requested ACP model"))?;
            return Ok(Action::Send(self.request(
                Phase::SelectingModel,
                "session/set_config_option",
                json!({"sessionId":self.session,"configId":"model","value":selector}),
            )));
        }
        if self.phase != Phase::SelectingEffort
            && let Some(effort) = &self.desired.reasoning_effort
            && output.resolved_reasoning_effort.as_ref() != Some(effort)
        {
            if self.desired.model.is_some() && self.desired.model != output.resolved_model {
                return Err(protocol("Harness did not select the requested model"));
            }
            if !config.catalog.reasoning_efforts.contains(effort) {
                return Err(protocol(
                    "Harness did not advertise the requested ACP reasoning effort",
                ));
            }
            return Ok(Action::Send(self.request(
                Phase::SelectingEffort,
                "session/set_config_option",
                json!({"sessionId":self.session,"configId":"reasoning_effort","value":effort}),
            )));
        }
        self.verify_selection(output)?;
        let prompt = std::mem::take(&mut self.prompt);
        Ok(Action::Started(Some(self.request(
            Phase::Prompting,
            "session/prompt",
            json!({"sessionId":self.session,"prompt":[{"type":"text","text":prompt}]}),
        ))))
    }

    fn response(&mut self, frame: &Value, output: &mut ParsedOutput) -> Result<Action, ApiError> {
        if self.cancelling && self.phase == Phase::Closing && frame["id"] == self.expected - 1 {
            return Ok(Action::Ignore);
        }
        if frame["id"] != self.expected {
            return Err(protocol("Unexpected Harness ACP response ID"));
        }
        if let Some(error) = frame.get("error").filter(|error| !error.is_null()) {
            if output.failure.is_none() {
                let failure = rpc_failure(error["code"].as_i64());
                output.failure = Some(failure.message.clone());
                output.failure_detail = Some(failure);
            }
            return Ok(match self.phase {
                Phase::SelectingModel | Phase::SelectingEffort | Phase::Prompting => {
                    Action::Closing(self.close_frame())
                }
                _ => self.finish(output),
            });
        }
        let result = &frame["result"];
        if !result.is_object() {
            return Err(protocol("Invalid Harness ACP result"));
        }
        match self.phase {
            Phase::Initializing => {
                if self.cancelling {
                    return Ok(self.finish(output));
                }
                let capabilities = &result["agentCapabilities"]["sessionCapabilities"];
                if result["protocolVersion"] != 1 || !capabilities["close"].is_object() {
                    return Err(protocol(
                        "Harness ACP must support protocol version 1 and session/close",
                    ));
                }
                let mut params = json!({"cwd":self.cwd,"mcpServers":[]});
                let method = if let Some(session) = &self.session {
                    if !capabilities["resume"].is_object() {
                        return Err(protocol("Harness does not support ACP session/resume"));
                    }
                    params["sessionId"] = json!(session);
                    "session/resume"
                } else {
                    "session/new"
                };
                Ok(Action::Send(self.request(
                    Phase::OpeningSession,
                    method,
                    params,
                )))
            }
            Phase::OpeningSession => {
                self.record_open_session(result, output)?;
                if self.cancelling {
                    let cancel = self.cancel_notification();
                    let close = self.close_frame();
                    return Ok(Action::Closing(json!([cancel, close])));
                }
                self.select_config(result, output)
            }
            Phase::SelectingModel | Phase::SelectingEffort => self.select_config(result, output),
            Phase::Prompting => {
                match required(&result["stopReason"])? {
                    "end_turn" => {}
                    "cancelled" => output.cancelled = true,
                    reason => {
                        let message = match reason {
                            "max_tokens" => "Harness reached the ACP token limit",
                            "max_turn_requests" => "Harness reached the ACP turn request limit",
                            "refusal" => "Harness refused the ACP prompt",
                            _ => return Err(protocol("Unknown Harness ACP stop reason")),
                        };
                        output.report_failure(&json!({"code":reason,"message":message}), message);
                    }
                }
                Ok(Action::Closing(self.close_frame()))
            }
            Phase::Closing if result.as_object().is_some_and(|value| value.is_empty()) => {
                Ok(self.finish(output))
            }
            Phase::Closing | Phase::Finished => {
                Err(protocol("Unexpected Harness ACP close result"))
            }
        }
    }

    pub(in crate::adapters) fn receive(
        &mut self,
        frame: &Value,
        output: &mut ParsedOutput,
    ) -> Result<Action, ApiError> {
        if frame["jsonrpc"] != "2.0" {
            return Err(protocol("Harness ACP requires JSON-RPC 2.0"));
        }
        let Some(method) = frame["method"].as_str() else {
            return self.response(frame, output);
        };
        let params = &frame["params"];
        let matches_session = self
            .session
            .as_ref()
            .is_some_and(|session| params["sessionId"] == *session);
        if let Some(id) = frame.get("id") {
            let key = id.to_string();
            if key.len() > 256 || self.reverse_ids.len() >= 4096 || !self.reverse_ids.insert(key) {
                return Err(protocol(
                    "Invalid, duplicate, or excessive Harness reverse requests",
                ));
            }
            return Ok(if method != "session/request_permission" {
                unsupported(id)
            } else if !matches_session || self.cancelling || self.phase != Phase::Prompting {
                Action::Send(acp_cancelled(id))
            } else {
                self.permissions.review(id, params)
            });
        }
        if !matches_session || method != "session/update" {
            return Ok(Action::Ignore);
        }
        let update = &params["update"];
        match update["sessionUpdate"].as_str() {
            Some("config_option_update")
                if !self.cancelling
                    && matches!(
                        self.phase,
                        Phase::SelectingModel | Phase::SelectingEffort | Phase::Prompting
                    ) =>
            {
                Self::config_update(update, output)?;
                if self.phase == Phase::Prompting {
                    self.verify_selection(output)?;
                }
                Ok(Action::Update)
            }
            Some("agent_message_chunk")
                if !self.cancelling
                    && self.phase == Phase::Prompting
                    && update["content"]["type"] == "text" =>
            {
                let text = update["content"]["text"]
                    .as_str()
                    .ok_or_else(|| protocol("Invalid Harness ACP message chunk"))?;
                output.append_delta(text);
                Ok(Action::Update)
            }
            Some("tool_call" | "tool_call_update")
                if matches!(self.phase, Phase::Prompting | Phase::Closing)
                    && (!self.cancelling
                        || matches!(update["status"].as_str(), Some("completed" | "failed"))) =>
            {
                self.permissions.update(update, output)
            }
            _ => Ok(Action::Ignore),
        }
    }
}
