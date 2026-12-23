use super::*;
use serde_json::Value;

#[derive(Default)]
struct Session {
    id: String,
    mode: String,
    input: String,
    workspace: Value,
    selection: Value,
    seq: u64,
    scenario: String,
}

impl Session {
    fn event(&mut self, kind: &str, payload: Value) {
        self.seq += 1;
        emit(json!({"method":"session/event","params":{
            "deliveryKind":"desktop-continuous","eventId":format!("event-{}",self.seq),
            "seq":self.seq,"timestamp":1,"sessionId":self.id,"turnId":"turn",
            "type":kind,"payload":payload,
        }}));
    }

    fn permission(&mut self, cwd: &Path) {
        let command = matches!(
            self.scenario.as_str(),
            "zcode-command"
                | "zcode-shell-outside"
                | "zcode-shell-compound"
                | "zcode-shell-unsandboxed"
        );
        let tool = if command { "Bash" } else { "Write" };
        let input = if command {
            let target = cwd.join("probe.txt");
            let outside = cwd.parent().unwrap().join("outside.txt");
            let command = match self.scenario.as_str() {
                "zcode-shell-outside" => format!("/usr/bin/touch {}", outside.display()),
                "zcode-shell-compound" => format!(
                    "/usr/bin/touch {}; /usr/bin/touch {}",
                    target.display(),
                    outside.display()
                ),
                _ => format!("/usr/bin/touch {}", target.display()),
            };
            json!({
                "command":command,"description":"Create a probe file",
                "dangerouslyDisableSandbox":self.scenario == "zcode-shell-unsandboxed",
            })
        } else {
            let path = match self.scenario.as_str() {
                "zcode-outside" => cwd.join("../outside.txt"),
                "zcode-symlink" => cwd.join("link/probe.txt"),
                "zcode-hardlink" => cwd.join("hardlink.txt"),
                _ => cwd.join("probe.txt"),
            };
            json!({"file_path":path,"content":"fixture-private-command"})
        };
        self.event(
            "model.streaming",
            json!({
                "kind":"tool_call","toolCallId":"call","toolName":tool,"input":input,
            }),
        );
        self.event(
            "tool.updated",
            json!({
                "kind":"scheduled","toolCallId":"call","toolName":tool,"inputRef":"model_stream",
                "inputOmitted":true,"inputByteLength":input.to_string().len(),
            }),
        );
        let mut permission = json!({
            "requestId":"permission","toolCallId":"call","toolName":tool,
            "input":input,"riskLevel":"medium","reason":"Tool has side effects and requires approval",
            "options":[
                {"optionId":"allow_once","kind":"allow_once","name":"Allow once",
                    "response":{"decision":"allow","reason":"Approved once"}},
                {"optionId":"allow_project","kind":"allow_always","name":"Always allow in this project",
                    "response":{"decision":"allow","permissionUpdates":[]}},
                {"optionId":"deny","kind":"deny","name":"Deny","response":{"decision":"deny"}},
            ],
        });
        let mut params = permission.clone();
        params["sessionId"] = json!(if self.scenario == "zcode-wrong-session" {
            "other"
        } else {
            &self.id
        });
        params["turnId"] = json!(if self.scenario == "zcode-wrong-turn" {
            "old"
        } else {
            "turn"
        });
        match self.scenario.as_str() {
            "zcode-wrong-tool" => params["toolCallId"] = json!("other"),
            "zcode-wrong-input" => params["input"]["content"] = json!("unreviewed"),
            "zcode-wrong-reason" => permission["reason"] = json!("Unrelated approval"),
            "zcode-always-only" => {
                params["options"].as_array_mut().unwrap().remove(0);
            }
            "zcode-allow-updates" => {
                params["options"][0]["response"]["permissionUpdates"] = json!([])
            }
            "zcode-duplicate-option" => params["options"][1]["optionId"] = json!("allow_once"),
            _ => {}
        }
        emit(json!({"id":"server-5","method":"interaction/requestPermission","params":params}));
        if !self.scenario.starts_with("zcode-no-notice") {
            self.event("permission.requested", permission);
        }
        if matches!(self.scenario.as_str(), "zcode-review" | "zcode-no-notice") {
            emit(json!({"id":"server-9","method":"interaction/requestPermission","params":params}));
        }
    }

    fn complete(&mut self, answer: &str) {
        self.event(
            "model.streaming",
            json!({"kind":"text_delta","delta":"partial"}),
        );
        self.event(
            "turn.completed",
            json!({
                "inputId":self.input,"response":answer,"resultType":"success",
                "toolCallCount":1,"tokenCount":1,"duration":1,
            }),
        );
        self.state("prompt_completed");
    }

    fn state(&self, reason: &str) {
        emit(json!({"method":"state.updated","params":{"sessionId":self.id,"reason":reason}}));
    }

    fn snapshot(&self) -> Value {
        json!({
            "protocol":{"name":"ZCode Protocol","version":1},
            "session":{"sessionId":self.id,"sessionKind":"interactive",
                "workspace":self.workspace,"mode":"build","status":"idle"},
            "settings":{"model":{"current":self.selection,"available":[{
                "ref":{"providerId":"fixture","modelId":"fixture-zcode"},
                "reasoning":{"levels":[{"value":"high"}],"defaultLevel":"high"},
            },{
                "ref":{"providerId":"fixture","modelId":"GLM-5.4"},
                "reasoning":{"levels":[{"value":"high"},{"value":"max"}],"defaultLevel":"max"},
            }]}},
        })
    }
}

fn emit_result(id: &Value, result: Value) {
    emit(json!({"id":id,"result":result}));
}

pub(super) fn run(args: &[String]) {
    let cwd = std::env::current_dir().unwrap();
    assert_eq!(
        args[..6],
        [
            "app-server",
            "--stdio",
            "--surface",
            "terminal",
            "--no-color",
            "--cwd"
        ]
    );
    let workspace = Path::new(&args[6]);
    assert!(workspace.is_absolute());
    assert_eq!(
        workspace.canonicalize().unwrap(),
        cwd.canonicalize().unwrap()
    );
    let mut session = Session::default();
    let mut stopped = false;
    let mut lines = io::stdin()
        .lock()
        .lines()
        .map(|line| serde_json::from_str::<Value>(&line.unwrap()).unwrap());
    while let Some(frame) = lines.next() {
        let id = &frame["id"];
        let p = &frame["params"];
        match frame["method"].as_str() {
            Some("session/create" | "session/resume") => {
                session.id = p["sessionId"].as_str().unwrap().to_owned();
                session.mode = p["mode"].as_str().unwrap_or("build").to_owned();
                session.workspace = p["workspace"].clone();
                session.selection = json!({
                    "providerId":"fixture","modelId":"fixture-zcode","options":{"reasoningLevel":"high"},
                });
                assert_eq!(p["workspace"]["workspacePath"], json!(workspace));
                assert_eq!(p["additionalDirectories"], json!([]));
                if frame["method"] == "session/resume" {
                    assert!(session.id.starts_with("sess_"));
                }
                if session.mode == "plan" || frame["method"] == "session/resume" {
                    assert_eq!(p["toolAllowlist"], json!(["Read", "Glob", "Grep"]));
                }
                emit(
                    json!({"id":"server-1","method":"session/requestRuntimePreferences","params":{
                        "sessionId":session.id,"scope":"runtime-materialization",
                    }}),
                );
                let preferences = lines.next().unwrap();
                assert_eq!(preferences["id"], "server-1");
                assert_eq!(preferences["result"]["additionalDirectories"], json!([]));
                assert_eq!(
                    preferences["result"]["askUserQuestionAutoResolutionEnabled"],
                    false
                );
                emit_result(id, session.snapshot());
            }
            Some("session/setModel") => {
                assert_eq!(p["sessionId"], session.id);
                assert_eq!(p["persistAsWorkspaceLastUsed"], false);
                assert_eq!(p["model"]["providerId"], "fixture");
                assert!(matches!(
                    p["model"]["modelId"].as_str(),
                    Some("GLM-5.4" | "fixture-zcode")
                ));
                session.selection = p["model"].clone();
                emit_result(id, session.snapshot());
            }
            Some("session/subscribe") => {
                assert_eq!(p["sessionId"], session.id);
                assert_eq!(p["deliveryKind"], "desktop-continuous");
                emit_result(
                    id,
                    json!({"sessionId":session.id,"eventSeq":session.seq,"events":[]}),
                );
            }
            Some("session/send" | "v4/command") if p["type"] != "stop" => {
                let resume = frame["method"] == "v4/command";
                assert_eq!(p["sessionId"], session.id);
                let intent = if resume {
                    assert_eq!(p["payload"]["mode"], "build");
                    assert_eq!(p["payload"]["requestedDelivery"], "startNow");
                    session.input = p["commandId"].as_str().unwrap().to_owned();
                    session.scenario = p["payload"]["text"].as_str().unwrap().to_owned();
                    emit_result(
                        id,
                        json!({
                            "status":"accepted","commandId":session.input,
                            "result":{"type":"inputAccepted","delivery":"startNow","inputId":session.input},
                        }),
                    );
                    json!({"mode":"build","planEnabled":p["payload"]["planEnabled"]})
                } else {
                    session.input = p["inputId"].as_str().unwrap().to_owned();
                    assert_eq!(p["queryId"], session.input);
                    session.scenario = p["content"].as_str().unwrap().to_owned();
                    emit_result(
                        id,
                        json!({"sessionId":session.id,"accepted":true,"stateRevision":1}),
                    );
                    Value::Null
                };
                session.event(
                    "turn.started",
                    json!({
                        "inputId":session.input,"queryId":session.input,"intent":intent,
                    }),
                );
                match session.scenario.as_str() {
                    "zcode-resume" => {
                        assert!(resume);
                        assert_eq!(intent["planEnabled"], true);
                        session.complete("same session");
                    }
                    "zcode-failure" => {
                        eprintln!("fixture startup diagnostic");
                        session.event("turn.failed", json!({
                            "inputId":session.input,"error":{"code":"FIXTURE","message":"fixture model failure"},
                        }));
                        session.state("prompt_failed");
                    }
                    "zcode-model" => session.complete("selected model"),
                    "zcode-plan" => {
                        assert_eq!(session.mode, "plan");
                        session.permission(&cwd);
                    }
                    _ => {
                        assert_eq!(session.mode, "build");
                        session.permission(&cwd);
                    }
                }
            }
            Some("session/stop" | "v4/command") => {
                stopped = true;
                assert_eq!(p["sessionId"], session.id);
                std::fs::write("fixture-zcode-stopped", "stop").unwrap();
                emit_result(id, json!({}));
            }
            Some("session/close") => {
                assert_eq!(p["sessionId"], session.id);
                emit_result(id, json!({"closed":true}));
                return;
            }
            None => {
                let decision = frame["result"]["decision"].as_str().unwrap();
                assert_eq!(frame["result"], json!({"decision":decision}));
                let can_allow = matches!(
                    session.scenario.as_str(),
                    "zcode-review" | "zcode-command" | "zcode-no-result"
                );
                assert!(decision == "deny" || can_allow && decision == "allow");
                assert_eq!(
                    id,
                    if session.scenario == "zcode-no-notice" {
                        "server-9"
                    } else {
                        "server-5"
                    }
                );
                if stopped {
                    std::fs::write("fixture-zcode-cancel-reply", decision).unwrap();
                    continue;
                }
                if decision == "allow" && session.scenario != "zcode-command" {
                    std::fs::write("probe.txt", "approved").unwrap();
                }
                session.event(
                    "permission.resolved",
                    json!({
                        "toolCallId":"call","requestId":"permission","decision":decision,
                    }),
                );
                if decision == "allow" && session.scenario != "zcode-no-result" {
                    session.event("tool.updated", json!({
                        "kind":"result","toolCallId":"call","result":{"success":decision=="allow",
                            "perf":{"detail":{"command":{"exitCode":0}}}},
                    }));
                }
                session.complete(decision);
            }
            method => panic!("unexpected method {method:?}"),
        }
    }
}
