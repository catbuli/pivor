use super::{
    ParsedOutput, ResolvedSettings, antigravity::Antigravity, codex::Codex,
    deepseek::approval::Deepseek, zcode::approval::Zcode,
};
use pivor_core::*;
use serde_json::{Value, json};
use std::path::{Component, Path};

pub(crate) struct NativeApproval {
    pub id: Value,
    pub item: String,
    pub kind: ApprovalKind,
    pub detail: String,
    pub allow: Value,
    pub deny: Value,
}

pub(crate) enum Action {
    Ignore,
    Send(Value),
    Started(Option<Value>),
    Draining,
    Closing(Value),
    Request(NativeApproval),
    Resolved(Value),
    PermissionDenied(Value, String),
    Finished(String),
    Update,
}

pub(crate) enum Interaction {
    Codex(Codex),
    Antigravity(Antigravity),
    Deepseek(Deepseek),
    Zcode(Box<Zcode>),
}

pub(super) fn acp_request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
}

pub(crate) fn acp_cancelled(id: &Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":{"outcome":{"outcome":"cancelled"}}})
}

pub(super) fn single_option<'a>(options: &'a [Value], kind: &str) -> Option<&'a str> {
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

pub(super) fn protocol(message: &str) -> ApiError {
    ApiError::new("approval_protocol", message)
}

pub(super) fn required(value: &Value) -> Result<&str, ApiError> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| protocol("Missing a required protocol field"))
}

fn strip_verbatim(path: &Path) -> &Path {
    #[cfg(windows)]
    if let Some(rest) = path.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        let b = rest.as_bytes();
        if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' {
            return Path::new(rest);
        }
    }
    path
}

pub(super) fn same_directory(cwd: &Path, value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|p| strip_verbatim(Path::new(p)) == strip_verbatim(cwd))
}

pub(super) fn local_path(cwd: &Path, value: &Value) -> bool {
    let Some(path) = value.as_str().filter(|s| !s.is_empty()) else {
        return false;
    };
    let cwd = strip_verbatim(cwd);
    let target = cwd.join(strip_verbatim(Path::new(path)));
    if !target.starts_with(cwd) || target.components().any(|v| v == Component::ParentDir) {
        return false;
    }
    for ancestor in target.ancestors() {
        if ancestor == cwd {
            return true;
        }
        match ancestor.symlink_metadata() {
            Ok(meta) if meta.is_symlink() => return false,
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return false,
            _ => {}
        }
    }
    false
}

pub(super) fn step(output: &mut ParsedOutput, mut step: ExecutionStep) {
    if let Some(id) = &mut step.id {
        *id = id.chars().take(128).collect();
    }
    output.steps.push(step);
}

pub(super) fn unsupported(id: &Value) -> Action {
    Action::Send(
        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unsupported request"}}),
    )
}

impl Interaction {
    pub fn start(
        config: &CliConfig,
        request: &StartTaskRequest,
        cwd: &Path,
        session: Option<&str>,
        desired: ResolvedSettings,
    ) -> Result<(Self, Value), ApiError> {
        match config.id {
            CliId::Codex => {
                let (state, init) = Codex::start(config, request, cwd, session);
                Ok((Self::Codex(state), init))
            }
            CliId::Antigravity => {
                let (state, init) = Antigravity::start(config, request, cwd, session);
                Ok((Self::Antigravity(state), init))
            }
            CliId::Deepseek => {
                let (state, init) = Deepseek::start(config, request, cwd, session, desired)?;
                Ok((Self::Deepseek(state), init))
            }
            CliId::Zcode => {
                let (state, init) = Zcode::start(config, request, cwd, session, desired)?;
                Ok((Self::Zcode(Box::new(state)), init))
            }
            _ => Err(protocol("Unsupported interactive CLI")),
        }
    }

    pub fn receive(&mut self, line: &str, output: &mut ParsedOutput) -> Result<Action, ApiError> {
        let frame: Value =
            serde_json::from_str(line).map_err(|_| protocol("Invalid interactive CLI JSON"))?;
        if !frame.is_object() {
            return Err(protocol("Invalid CLI message"));
        }
        if !self.is_deepseek()
            && !self.is_zcode()
            && frame.get("error").is_some_and(|e| !e.is_null())
        {
            output.report_failure(&frame["error"], "The interactive CLI rejected the request");
            output.completed = true;
            return Ok(Action::Update);
        }
        if frame.get("id").is_some() && !(frame["id"].is_string() || frame["id"].is_number()) {
            return Err(protocol("Invalid RPC ID"));
        }
        output.steps.clear();
        match self {
            Self::Codex(state) => state.receive(&frame, output),
            Self::Antigravity(state) => state.receive(&frame, output),
            Self::Deepseek(state) => state.receive(&frame, output),
            Self::Zcode(state) => state.receive(&frame, output),
        }
    }

    pub fn cancel<'a>(&mut self, pending: impl Iterator<Item = &'a Value>) -> Option<Value> {
        match self {
            Self::Codex(state) => state.cancel(),
            Self::Antigravity(state) => state.cancel(pending),
            Self::Deepseek(state) => state.cancel(pending),
            Self::Zcode(state) => state.cancel(pending),
        }
    }

    pub fn is_deepseek(&self) -> bool {
        matches!(self, Self::Deepseek(_))
    }

    pub fn is_zcode(&self) -> bool {
        matches!(self, Self::Zcode(_))
    }

    pub fn permission_notice_deadline(&self) -> Option<tokio::time::Instant> {
        match self {
            Self::Zcode(state) => state.notice_deadline(),
            _ => None,
        }
    }

    pub fn deny_unmatched_permissions(&mut self) -> Vec<Value> {
        match self {
            Self::Zcode(state) => state.deny_unmatched(),
            _ => Vec::new(),
        }
    }

    pub fn cancel_close(&mut self) -> Option<Value> {
        match self {
            Self::Deepseek(state) => state.cancel_close(),
            Self::Zcode(state) => state.cancel_close(),
            _ => None,
        }
    }

    pub fn awaiting_prompt_response(&self) -> bool {
        match self {
            Self::Deepseek(state) => state.awaiting_prompt_response(),
            Self::Zcode(state) => state.awaiting_stop(),
            _ => false,
        }
    }

    pub fn still_local(&self, item: &str) -> bool {
        match self {
            Self::Deepseek(state) => state.still_local(item),
            Self::Zcode(state) => state.still_local(item),
            _ => true,
        }
    }
}
