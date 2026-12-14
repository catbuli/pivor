use super::{antigravity::Antigravity, codex::Codex};
use crate::clis::ParsedOutput;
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
    Request(NativeApproval),
    Resolved(Value),
    Finished(String),
    Update,
}

pub(crate) enum Interaction {
    Codex(Codex),
    Antigravity(Antigravity),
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

pub(super) fn step(output: &mut ParsedOutput, id: &str, title: &str, state: ExecutionStepState) {
    let id = id.chars().take(128).collect::<String>();
    output
        .steps
        .push(super::execution_step(Some(&id), title, state, None, None));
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
            _ => Err(protocol("Unsupported interactive CLI")),
        }
    }

    pub fn receive(&mut self, line: &str, output: &mut ParsedOutput) -> Result<Action, ApiError> {
        let frame: Value =
            serde_json::from_str(line).map_err(|_| protocol("Invalid interactive CLI JSON"))?;
        if !frame.is_object() {
            return Err(protocol("Invalid CLI message"));
        }
        if frame.get("error").is_some_and(|e| !e.is_null()) {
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
        }
    }

    pub fn cancel<'a>(&self, pending: impl Iterator<Item = &'a Value>) -> Option<Value> {
        match self {
            Self::Codex(state) => state.cancel(),
            Self::Antigravity(state) => state.cancel(pending),
        }
    }
}
