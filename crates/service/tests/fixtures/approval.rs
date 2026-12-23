use super::*;
use serde_json::Value;

pub fn run(args: &[String]) {
    let codex = args[0] == "app-server";
    let cwd = std::env::current_dir().unwrap();
    if !codex {
        let (prefix, extra_args) = args.split_at(3);
        assert_eq!(prefix, ["acp", "--stdio", "--sandbox"]);
        for pair in extra_args.chunks(2) {
            let [flag, directory] = pair else {
                panic!("expected an --add-dir directory pair");
            };
            assert_eq!(flag, "--add-dir");
            let directory = Path::new(directory);
            assert!(
                directory.is_absolute() && directory.is_dir(),
                "invalid --add-dir directory: {directory:?}"
            );
        }
        std::fs::write(
            cwd.join("fixture-args.json"),
            serde_json::to_vec(args).unwrap(),
        )
        .unwrap();
    }
    let mut scenario = String::new();
    let mut answered = 0;
    for line in io::stdin().lock().lines() {
        let f: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let id = &f["id"];
        let p = &f["params"];
        let result = match f["method"].as_str() {
            Some("initialize") => {
                json!({"protocolVersion":1,"agentCapabilities":{"loadSession":true}})
            }
            Some("initialized") => continue,
            Some("thread/start" | "thread/resume") => {
                assert_eq!(p["approvalPolicy"], "untrusted");
                assert_eq!(p["approvalsReviewer"], "user");
                let mode = if p["sandbox"] == "read-only" {
                    "readOnly"
                } else {
                    "workspaceWrite"
                };
                json!({"thread":{"id":"thread"},"approvalPolicy":"untrusted","approvalsReviewer":"user","cwd":p["cwd"],"sandbox":{"type":mode,"networkAccess":false,"writableRoots":[]}})
            }
            Some("session/new" | "session/load") => json!({"sessionId":"thread"}),
            Some("session/set_mode") => json!({}),
            Some("turn/start" | "session/prompt") => {
                if codex {
                    let prompt = p["input"][0]["text"].as_str().unwrap();
                    scenario = prompt.into();
                    if prompt == "schema" {
                        assert_eq!(
                            p["outputSchema"],
                            json!({"type":"object","properties":{"result":{"type":"string"}},"required":["result"],"additionalProperties":false})
                        );
                    }
                    emit(json!({"id":id,"result":{"turn":{"id":"turn"}}}));
                    if matches!(prompt, "file" | "outside") {
                        let path = if prompt == "file" {
                            cwd.join("sample.txt")
                        } else {
                            cwd.join("../other.txt")
                        };
                        emit(
                            json!({"method":"item/started","params":{"threadId":"thread","turnId":"turn","item":{"type":"fileChange","id":"item","changes":[{"path":path,"kind":{"type":"add"},"diff":"fixture-private-command"}]}}}),
                        );
                        emit(
                            json!({"id":0,"method":"item/fileChange/requestApproval","params":{"threadId":"thread","turnId":"turn","itemId":"item"}}),
                        );
                        continue;
                    }
                    let mut params = json!({"threadId":"thread","turnId":"turn","kind":"command","environmentId":"local","cwd":cwd,"itemId":"item","command":"fixture-private-command","availableDecisions":["accept","cancel"]});
                    if prompt == "extra" {
                        params["additionalPermissions"] = json!({"network":true})
                    }
                    if prompt == "mismatch" {
                        params["turnId"] = json!("unrelated")
                    }
                    emit(
                        json!({"id":0,"method":"item/commandExecution/requestApproval","params":params}),
                    );
                    if matches!(prompt, "multiple" | "withdraw") {
                        if prompt == "withdraw" {
                            emit(
                                json!({"method":"serverRequest/resolved","params":{"threadId":"thread","requestId":0}}),
                            );
                        }
                        params["itemId"] = json!("second");
                        params["command"] = json!("second-command");
                        emit(
                            json!({"id":1,"method":"item/commandExecution/requestApproval","params":params}),
                        );
                    }
                } else {
                    let prompt = p["prompt"][0]["text"].as_str().unwrap();
                    let option = if prompt == "extra" {
                        "allow_always"
                    } else {
                        "allow_once"
                    };
                    let path = cwd.join("file.txt");
                    emit(
                        json!({"id":"op","method":"session/request_permission","params":{"sessionId":"thread","toolCall":{"toolCallId":"item","kind":"edit","name":"write_file","rawInput":{"Path":path},"locations":[{"path":path}],"content":[{"type":"diff","path":path,"newText":"fixture-private-command"}]},"options":[{"kind":"reject_once","optionId":"opt-17"},{"kind":option,"optionId":"opt-42"}]}}),
                    );
                }
                continue;
            }
            Some("turn/interrupt") => return,
            Some("session/cancel") => {
                assert_eq!(p["sessionId"], "thread");
                scenario = "cancelled".into();
                continue;
            }
            None if codex => {
                let item = if id == 1 { "second" } else { "item" };
                let kind = if matches!(scenario.as_str(), "file" | "outside") {
                    "fileChange"
                } else {
                    "commandExecution"
                };
                let decision = &f["result"]["decision"];
                assert!(decision == "accept" || decision == "decline");
                if scenario == "multiple" {
                    assert_eq!(id, 1 - answered);
                    assert_eq!(decision, if id == 1 { "decline" } else { "accept" });
                } else {
                    assert_eq!(id, u64::from(scenario == "withdraw"));
                }
                answered += 1;
                emit(
                    json!({"method":"serverRequest/resolved","params":{"threadId":"thread","requestId":id}}),
                );
                if scenario != "no-result" {
                    emit(
                        json!({"method":"item/completed","params":{"threadId":"thread","turnId":"turn","item":{"id":item,"type":kind,"status":if decision=="accept" {"completed"}else{"declined"}}}}),
                    );
                }
                if scenario == "multiple" && answered == 1 {
                    continue;
                }
                let text = if scenario == "schema" {
                    json!({"result":decision}).to_string()
                } else {
                    decision.as_str().unwrap().to_owned()
                };
                emit(
                    json!({"method":"item/completed","params":{"threadId":"thread","turnId":"turn","item":{"type":"agentMessage","text":text}}}),
                );
                emit(
                    json!({"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn","status":"completed"}}}),
                );
                return;
            }
            None => {
                assert_eq!(id, "op");
                if scenario == "cancelled" {
                    assert_eq!(f["result"]["outcome"], json!({"outcome":"cancelled"}));
                    std::fs::write(cwd.join("cancellation-received"), "op").unwrap();
                    emit(json!({"id":4,"result":{"stopReason":"cancelled"}}));
                    return;
                }
                assert_eq!(f["result"]["outcome"]["outcome"], "selected");
                let option = match f["result"]["outcome"]["optionId"].as_str() {
                    Some("opt-42") => "allow",
                    Some("opt-17") => "deny",
                    _ => panic!("unknown option ID"),
                };
                emit(
                    json!({"method":"session/update","params":{"sessionId":"thread","update":{"sessionUpdate":"tool_call_update","toolCallId":"item","status":if option=="allow" {"completed"}else{"failed"}}}}),
                );
                emit(
                    json!({"method":"session/update","params":{"sessionId":"thread","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":option}}}}),
                );
                emit(json!({"id":4,"result":{"stopReason":"end_turn"}}));
                return;
            }
            _ => panic!("unexpected frame"),
        };
        emit(json!({"id":id,"result":result}));
    }
}
