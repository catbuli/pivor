use crate::adapters::{ParsedOutput, execution_step, first_nonblank, interaction::*};
use pivor_core::*;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
};
use tokio::process::Command;

pub(in crate::adapters) fn interactive_command(command: &mut Command, config: &CliConfig) {
    command.args(["acp", "--stdio", "--sandbox"]);
    let (_, writable_roots) = super::sandbox_options(config);
    super::add_writable_roots(command, writable_roots);
}

pub(in crate::adapters) fn approval_mode(permission: PermissionMode) -> &'static str {
    match permission {
        PermissionMode::ReadOnly => "plan",
        PermissionMode::AllowEdits => "default",
    }
}

pub(crate) struct Antigravity {
    cwd: PathBuf,
    writable_roots: Vec<PathBuf>,
    session: Option<String>,
    mode: &'static str,
    expected: u64,
    prompting: bool,
    requests: VecDeque<(&'static str, Value)>,
}

fn ingest_config_options(output: &mut ParsedOutput, value: &Value) {
    let options = value["configOptions"].as_array().into_iter().flatten();
    let model = options.clone().filter(|option| option["id"] == "model");
    output.set_resolved_model(crate::adapters::first_nonblank(
        model
            .map(|option| &option["currentValue"])
            .chain([&value["models"]["currentModelId"]]),
    ));
    let effort = options.filter(|option| {
        matches!(
            option["id"].as_str(),
            Some("thought_level" | "reasoning_effort" | "effort")
        )
    });
    output.set_resolved_reasoning_effort(crate::adapters::first_nonblank(
        effort.map(|option| &option["currentValue"]),
    ));
}

impl Antigravity {
    pub(in crate::adapters) fn start(
        config: &CliConfig,
        task: &StartTaskRequest,
        cwd: &Path,
        session: Option<&str>,
    ) -> (Self, Value) {
        let mode = approval_mode(config.permission);
        let (_, writable_roots) = super::sandbox_options(config);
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
                writable_roots: writable_roots.iter().map(PathBuf::from).collect(),
                session: session.map(str::to_owned),
                mode,
                expected: 1,
                prompting: false,
                requests,
            },
            acp_request(
                1,
                "initialize",
                json!({"protocolVersion":1,"clientCapabilities":{},"clientInfo":{"name":"pivor","version":env!("CARGO_PKG_VERSION")}}),
            ),
        )
    }

    pub(in crate::adapters) fn cancel<'a>(
        &self,
        pending: impl Iterator<Item = &'a Value>,
    ) -> Option<Value> {
        let mut frames = vec![
            json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":self.session.as_ref()?}}),
        ];
        frames.extend(pending.map(acp_cancelled));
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
            return Ok(Action::Send(acp_request(2, method, params)));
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
        ingest_config_options(output, result);
        if let Some((method, mut params)) = self.requests.pop_front() {
            self.prompting = method == "session/prompt";
            params["sessionId"] = json!(self.session);
            let frame = acp_request(self.expected, method, params);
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
        let matches_session = self
            .session
            .as_ref()
            .is_some_and(|id| p["sessionId"] == *id);
        let same_session = self.prompting && matches_session;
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
                return Ok(Action::Send(acp_cancelled(id)));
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
                execution_step(
                    Some(item),
                    "Approval outside task permissions",
                    ExecutionStepState::Failed,
                    tool_kind(tool),
                    None,
                ),
            );
            return Ok(Action::Send(deny));
        }
        if !matches_session || method != "session/update" {
            return Ok(Action::Ignore);
        }
        let u = &p["update"];
        if u["sessionUpdate"] == "config_option_update" {
            ingest_config_options(output, u);
            return Ok(Action::Update);
        }
        if !same_session {
            return Ok(Action::Ignore);
        }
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
                let exit_code = u["rawOutput"]["exit_code"].as_i64();
                let state = match u["status"].as_str() {
                    Some("completed") if exit_code.is_some_and(|code| code != 0) => {
                        ExecutionStepState::Failed
                    }
                    Some("completed") => ExecutionStepState::Completed,
                    Some("failed") => ExecutionStepState::Failed,
                    _ => ExecutionStepState::Running,
                };
                let kind = tool_kind(u);
                let input = &u["rawInput"];
                let (label, detail) = match kind {
                    Some(ExecutionStepKind::Command) => (
                        "Command",
                        first_nonblank([&input["CommandLine"], &input["command"]]),
                    ),
                    Some(ExecutionStepKind::FileChange) => (
                        "File change",
                        first_nonblank([
                            &input["Path"],
                            &input["TargetFile"],
                            &u["locations"][0]["path"],
                        ]),
                    ),
                    _ => ("Tool", None),
                };
                let title = first_nonblank([&u["title"], &u["name"]]).unwrap_or(label);
                let mut tool_step = execution_step(Some(id), title, state, kind, detail);
                tool_step.exit_code = exit_code.and_then(|code| i32::try_from(code).ok());
                step(output, tool_step);
                Ok(if state == ExecutionStepState::Running {
                    Action::Update
                } else {
                    Action::Finished(id.into())
                })
            }
            _ => Ok(Action::Ignore),
        }
    }

    fn matches_writable_root(&self, matches: impl Fn(&Path) -> bool) -> bool {
        self.writable_roots.iter().any(|root| {
            matches(root)
                && root
                    .symlink_metadata()
                    .is_ok_and(|metadata| metadata.is_dir())
                && root
                    .canonicalize()
                    .is_ok_and(|canonical| canonical == *root)
        })
    }

    fn permits_file_path(&self, path: &Value) -> bool {
        local_path(&self.cwd, path)
            || (path
                .as_str()
                .is_some_and(|path| Path::new(path).is_absolute())
                && self.matches_writable_root(|root| {
                    !same_directory(root, path) && local_path(root, path)
                }))
    }

    fn permits_command_directory(&self, cwd: &Value) -> bool {
        same_directory(&self.cwd, cwd)
            || self.matches_writable_root(|root| same_directory(root, cwd))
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
                    || (!args["Cwd"].is_null() && !self.permits_command_directory(&args["Cwd"]))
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
                if !self.permits_file_path(path)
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

fn tool_kind(tool: &Value) -> Option<ExecutionStepKind> {
    use ExecutionStepKind::*;
    Some(match tool["kind"].as_str()? {
        "execute" => Command,
        "edit" | "delete" | "move" => FileChange,
        "read" => FileRead,
        "search" | "fetch" => Search,
        "think" => Message,
        "other" | "switch_mode" => Tool,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn review_session(cwd: &Path, root: &Path, permission: PermissionMode) -> Antigravity {
        let mut config = Settings::default()
            .clis
            .into_iter()
            .find(|cli| cli.id == CliId::Antigravity)
            .unwrap();
        config.permission = permission;
        config.interactive_approval = true;
        config.antigravity_sandbox.writable_roots = vec![root.to_str().unwrap().into()];
        let request = serde_json::from_value(json!({
            "cli_id":"antigravity","cwd":cwd,"prompt":"run"
        }))
        .unwrap();
        let (mut adapter, _) = Antigravity::start(&config, &request, cwd, Some("session"));
        adapter.prompting = true;
        adapter
    }

    fn edit_tool(path: &Path) -> Value {
        json!({
            "toolCallId":"file",
            "kind":"edit",
            "name":"write_file",
            "rawInput":{"Path":path},
            "content":[{"type":"diff","path":path,"newText":"new content"}],
            "locations":[{"path":path}]
        })
    }

    fn command_tool(cwd: &Path, bypass: bool) -> Value {
        json!({
            "kind":"execute",
            "name":"run_command",
            "rawInput":{"CommandLine":"pwd","Cwd":cwd,"BypassSandbox":bypass}
        })
    }

    #[test]
    fn acp_requests_one_time_user_approval_for_edits_in_an_added_root() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let cwd = base.join("workspace");
        let root = base.join("extra");
        std::fs::create_dir(&cwd).unwrap();
        std::fs::create_dir(&root).unwrap();
        let target = root.join("edited.txt");
        let frame = json!({
            "id":17,
            "method":"session/request_permission",
            "params":{
                "sessionId":"session",
                "toolCall":edit_tool(&target),
                "options":[
                    {"kind":"allow_once","optionId":"once"},
                    {"kind":"allow_always","optionId":"always"},
                    {"kind":"reject_once","optionId":"reject"}
                ]
            }
        });
        let mut output = ParsedOutput::default();
        let mut writable = review_session(&cwd, &root, PermissionMode::AllowEdits);
        let Action::Request(request) = writable.receive(&frame, &mut output).unwrap() else {
            panic!("Expected an approval request");
        };
        assert!(matches!(request.kind, ApprovalKind::FileChange));
        assert_eq!(request.allow["result"]["outcome"]["optionId"], "once");
        assert_eq!(request.deny["result"]["outcome"]["optionId"], "reject");

        let mut read_only = review_session(&cwd, &root, PermissionMode::ReadOnly);
        let Action::Send(response) = read_only.receive(&frame, &mut output).unwrap() else {
            panic!("Expected the read-only request to be rejected");
        };
        assert_eq!(response["result"]["outcome"]["optionId"], "reject");
        assert!(read_only.review(&command_tool(&root, false)).is_none());
    }

    #[test]
    fn acp_preserves_file_and_command_boundaries_with_an_added_root() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let cwd = base.join("workspace");
        let root = base.join("extra");
        let root_path = root.to_str().unwrap();
        let separator = std::path::MAIN_SEPARATOR;
        std::fs::create_dir(&cwd).unwrap();
        std::fs::create_dir_all(root.join("nested")).unwrap();
        let adapter = review_session(&cwd, &root, PermissionMode::AllowEdits);

        assert!(adapter.review(&edit_tool(Path::new("file.txt"))).is_some());
        assert!(
            adapter
                .review(&edit_tool(&root.join("nested/file.txt")))
                .is_some()
        );
        for invalid in [
            root.clone(),
            PathBuf::from(format!(
                "{root_path}{separator}nested{separator}..{separator}file.txt"
            )),
            base.join("extra-neighbor/file.txt"),
            PathBuf::from("../extra/file.txt"),
        ] {
            assert!(
                adapter.review(&edit_tool(&invalid)).is_none(),
                "{invalid:?}"
            );
        }
        for field in ["content", "locations"] {
            let mut edit = edit_tool(&root.join("file.txt"));
            edit[field][0]["path"] = json!(root.join("other.txt"));
            assert!(adapter.review(&edit).is_none());
        }

        for allowed in [&cwd, &root] {
            assert!(adapter.review(&command_tool(allowed, false)).is_some());
            assert!(adapter.review(&command_tool(allowed, true)).is_none());
        }
        for invalid in [
            base.clone(),
            root.join("nested"),
            PathBuf::from(format!("{root_path}{separator}..{separator}extra")),
            PathBuf::from("."),
        ] {
            assert!(
                adapter.review(&command_tool(&invalid, false)).is_none(),
                "{invalid:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn acp_rejects_symlinks_in_an_added_root_and_replacements_of_it() {
        use std::{fs, os::unix::fs::symlink};

        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let cwd = base.join("workspace");
        let parent = base.join("extra");
        let root = parent.join("nested");
        let outside = base.join("outside");
        fs::create_dir(&cwd).unwrap();
        fs::create_dir_all(&root).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("file.txt"), "outside").unwrap();
        let adapter = review_session(&cwd, &root, PermissionMode::AllowEdits);

        symlink(&outside, root.join("link")).unwrap();
        symlink(outside.join("file.txt"), cwd.join("file.txt")).unwrap();
        assert!(
            adapter
                .review(&edit_tool(&root.join("link/file.txt")))
                .is_none()
        );
        assert!(adapter.review(&edit_tool(Path::new("file.txt"))).is_none());
        assert!(adapter.review(&edit_tool(&root.join("file.txt"))).is_some());

        let moved_root = base.join("moved-root");
        fs::rename(&root, &moved_root).unwrap();
        symlink(&outside, &root).unwrap();
        assert!(adapter.review(&edit_tool(&root.join("file.txt"))).is_none());
        assert!(adapter.review(&command_tool(&root, false)).is_none());

        fs::remove_file(&root).unwrap();
        fs::rename(&moved_root, &root).unwrap();
        let moved_parent = base.join("moved-parent");
        fs::rename(&parent, &moved_parent).unwrap();
        symlink(&moved_parent, &parent).unwrap();
        assert!(adapter.review(&edit_tool(&root.join("file.txt"))).is_none());
        assert!(adapter.review(&command_tool(&root, false)).is_none());
    }

    #[test]
    fn acp_preserves_known_tool_kinds_and_native_exit_codes() {
        let config = Settings::default()
            .clis
            .into_iter()
            .find(|config| config.id == CliId::Antigravity)
            .unwrap();
        let cwd = Path::new("/workspace");
        let request: StartTaskRequest =
            serde_json::from_value(json!({"cli_id":"antigravity","cwd":cwd,"prompt":"run"}))
                .unwrap();
        let (mut cli, _) = Antigravity::start(&config, &request, cwd, Some("session"));
        cli.prompting = true;
        let mut output = ParsedOutput::default();
        let updates = [
            json!({"sessionUpdate":"tool_call","toolCallId":"test","kind":"execute","status":"in_progress","rawInput":{"CommandLine":"cargo test"}}),
            json!({"sessionUpdate":"tool_call_update","toolCallId":"test","status":"completed","rawOutput":{"exit_code":2}}),
            json!({"sessionUpdate":"tool_call","toolCallId":"write","kind":"edit","status":"completed","rawInput":{"TargetFile":"src/lib.rs"}}),
            json!({"sessionUpdate":"tool_call_update","toolCallId":"unknown","kind":"custom","status":"completed","rawOutput":{"exit_code":"0"}}),
        ];
        for update in updates {
            cli.receive(&json!({"method":"session/update","params":{"sessionId":"session","update":update}}), &mut output).unwrap();
        }
        let [start, end, edit, unknown] = output.steps.as_slice() else {
            unreachable!()
        };
        assert_eq!(start.kind, Some(ExecutionStepKind::Command));
        assert_eq!(start.detail.as_deref(), Some("cargo test"));
        assert_eq!(start.exit_code, None);
        assert_eq!(end.kind, None);
        assert_eq!(end.state, ExecutionStepState::Failed);
        assert_eq!(end.exit_code, Some(2));
        assert_eq!(edit.kind, Some(ExecutionStepKind::FileChange));
        assert_eq!(edit.exit_code, None);
        assert_eq!(unknown.kind, None);
        assert_eq!(unknown.exit_code, None);

        let task: TaskRecord = serde_json::from_value(json!({
            "id":"task", "cli_id":"antigravity", "cwd":cwd, "prompt":"run",
            "state":"succeeded", "created_at":"", "updated_at":"",
            "interactive_approval":true, "output":"done", "output_truncated":false,
            "events":[{"sequence":1,"kind":"interactive","text":"","steps":output.steps}]
        }))
        .unwrap();
        let evidence =
            crate::adapters::handoff_evidence(&task, &crate::adapters::EvidencePolicy::default());
        assert!(evidence.completeness.tool_trace_available);
        assert_eq!(
            evidence.actions[0].kind,
            crate::adapters::ActionKind::Verification
        );
        assert_eq!(evidence.actions[0].exit_code, Some(2));
        assert_eq!(
            evidence.actions[0].state,
            crate::adapters::ActionState::Failed
        );
    }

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

    #[test]
    fn captures_current_acp_configuration_throughout_the_handshake() {
        let mut config = Settings::default()
            .clis
            .into_iter()
            .find(|cli| cli.id == CliId::Antigravity)
            .unwrap();
        config.model = Some("requested".into());
        let cwd = Path::new("/workspace");
        let task: StartTaskRequest = serde_json::from_value(
            json!({"cli_id":"antigravity","cwd":cwd,"prompt":"run","reasoning_effort":"max"}),
        )
        .unwrap();
        for session in [None, Some("session")] {
            let (mut cli, _) = Antigravity::start(&config, &task, cwd, session);
            let mut output = ParsedOutput::default();
            for (id, result) in [
                (
                    1,
                    json!({"protocolVersion":1,"agentCapabilities":{"loadSession":true}}),
                ),
                (
                    2,
                    json!({"sessionId":"session","models":{"currentModelId":"default"},"configOptions":[
                        {"id":"thought_level","currentValue":"low"}
                    ]}),
                ),
            ] {
                cli.receive(&json!({"id":id,"result":result}), &mut output)
                    .unwrap();
            }
            assert_eq!(output.resolved_model.as_deref(), Some("default"));
            assert_eq!(output.resolved_reasoning_effort.as_deref(), Some("low"));
            cli.receive(&json!({"id":3,"result":{}}), &mut output)
                .unwrap();
            cli.receive(
                &json!({"id":4,"result":{"configOptions":[
                    {"id":"model","currentValue":"actual"}
                ]}}),
                &mut output,
            )
            .unwrap();
            assert_eq!(output.resolved_model.as_deref(), Some("actual"));
            for (session, effort) in [("other", "ignored"), ("session", "high")] {
                cli.receive(
                    &json!({"method":"session/update","params":{"sessionId":session,"update":{
                        "sessionUpdate":"config_option_update",
                        "configOptions":[{"id":"reasoning_effort","currentValue":effort}]
                    }}}),
                    &mut output,
                )
                .unwrap();
                assert_ne!(output.resolved_reasoning_effort.as_deref(), Some("ignored"));
            }
            assert_eq!(output.resolved_reasoning_effort.as_deref(), Some("high"));
            cli.receive(
                &json!({"id":5,"result":{"configOptions":[
                    {"id":"effort","currentValue":"max"}
                ]}}),
                &mut output,
            )
            .unwrap();
            assert_eq!(output.resolved_reasoning_effort.as_deref(), Some("max"));
        }
    }
}
