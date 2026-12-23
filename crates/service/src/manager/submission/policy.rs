use super::Origin;
use crate::manager::configuration::{restrict_to_read_only, validate_cli_permissions};
use pivor_core::*;
use std::path::Path;

pub(in crate::manager) struct ResolvedTaskInput {
    pub(in crate::manager) cli_id: CliId,
    pub(in crate::manager) agent_id: Option<AgentId>,
    pub(in crate::manager) agent_name: Option<String>,
    agent_permission: Option<PermissionMode>,
    pub(in crate::manager) agent_fallback_reason: Option<AgentFallbackReason>,
    pub(in crate::manager) instructions: Option<String>,
}

impl ResolvedTaskInput {
    pub(in crate::manager) fn context_summary(cli_id: CliId) -> Self {
        Self {
            cli_id,
            agent_id: None,
            agent_name: None,
            agent_permission: None,
            agent_fallback_reason: None,
            instructions: None,
        }
    }

    pub(super) fn resolve(
        request: &mut StartTaskRequest,
        origin: &Origin,
        settings: &Settings,
    ) -> Result<Self, ApiError> {
        let previous = origin.previous_turn();
        let lookup = |id: &AgentId| settings.agents.iter().find(|agent| agent.id == *id);
        let (agent, fallback) = if let Some(task) = previous
            && let Some(id) = &task.agent_id
        {
            match lookup(id) {
                None => (None, Some(AgentFallbackReason::Deleted)),
                Some(agent) if !agent.enabled => (None, Some(AgentFallbackReason::Disabled)),
                Some(agent) if agent.cli_id != task.cli_id => {
                    (None, Some(AgentFallbackReason::CliChanged))
                }
                Some(agent) => (Some(agent), None),
            }
        } else if let Some(id) = &request.agent_id {
            let agent = lookup(id).ok_or_else(|| {
                ApiError::new("agent_not_found", "The selected agent does not exist")
            })?;
            if !agent.enabled {
                return Err(ApiError::new(
                    "agent_disabled",
                    "The selected agent is disabled",
                ));
            }
            (Some(agent), None)
        } else {
            (None, None)
        };
        let cli_id = request
            .cli_id
            .or_else(|| agent.map(|agent| agent.cli_id))
            .ok_or_else(|| ApiError::new("invalid_request", "Missing task target"))?;
        if cli_id == CliId::Zcode && previous.is_some() {
            if request.model.is_some() || request.reasoning_effort.is_some() {
                return Err(ApiError::new(
                    "unsupported_capability",
                    "ZCode resumes with the session's model and reasoning level. Start a new session to override them",
                ));
            }
        } else if let Some(agent) = agent {
            request.model = request.model.take().or_else(|| agent.model.clone());
            request.reasoning_effort = request
                .reasoning_effort
                .take()
                .or_else(|| agent.reasoning_effort.clone());
        }
        if matches!(origin, Origin::New) {
            request.worktree = request
                .worktree
                .or_else(|| agent.and_then(|agent| agent.worktree));
        }
        request.cli_id = Some(cli_id);
        request.agent_id = None;
        Ok(Self {
            cli_id,
            agent_id: agent.map(|agent| agent.id.clone()),
            agent_name: agent.map(|agent| agent.name.clone()),
            agent_permission: agent.and_then(|agent| agent.permission),
            agent_fallback_reason: fallback,
            instructions: agent
                .filter(|_| previous.is_none())
                .and_then(|agent| agent.instructions.clone()),
        })
    }
}

pub(super) fn resolve_permissions(
    config: &mut CliConfig,
    requested: Option<PermissionMode>,
    input: &ResolvedTaskInput,
    origin: &Origin,
    settings_revision: u32,
) -> Result<PermissionContext, ApiError> {
    let configured = config.permission;
    let previous_permission = origin.previous_turn().and_then(|task| task.permission);
    let (permission, source) = match requested {
        Some(value) => (value, PermissionSource::Request),
        None if origin.handoff().is_some() => {
            (PermissionMode::ReadOnly, PermissionSource::HandoffDefault)
        }
        None if input.agent_fallback_reason.is_some()
            && previous_permission == Some(PermissionMode::ReadOnly) =>
        {
            (PermissionMode::ReadOnly, PermissionSource::ResumeFallback)
        }
        None => match input.agent_permission {
            Some(value) => (value, PermissionSource::Agent),
            None => (configured, PermissionSource::Settings),
        },
    };
    if configured == PermissionMode::ReadOnly && permission == PermissionMode::AllowEdits {
        return Err(ApiError::new(
            "permission_escalation_denied",
            "A task cannot grant additional permissions. Enable edits for this CLI in Pivor settings first",
        ));
    }
    if permission == PermissionMode::ReadOnly
        && let Some(restriction) = crate::adapters::read_only_restriction(config.id)
    {
        return Err(ApiError::new("unsupported_permission", restriction));
    }
    if permission == PermissionMode::ReadOnly {
        restrict_to_read_only(config);
    } else {
        config.permission = permission;
        if config.interactive_approval {
            config.antigravity_sandbox.allowed_domains.clear();
        }
        if !crate::adapters::deepseek::uses_writable_roots(config) {
            config.deepseek_sandbox.writable_roots.clear();
        }
    }
    Ok(PermissionContext {
        configured,
        requested,
        agent_permission: input.agent_permission,
        source,
        settings_revision,
        previous_permission,
        native_mode: crate::adapters::native_mode(config),
        codex_sandbox: crate::adapters::sandbox_summary(config),
        auto_review: config.auto_review,
        antigravity_sandbox: crate::adapters::antigravity_sandbox_summary(config),
        deepseek_sandbox: crate::adapters::deepseek::sandbox_summary(config),
    })
}

pub(super) fn validate_workspace(cwd: &Path, settings: &Settings) -> Result<(), ApiError> {
    if settings.restrict_workspaces
        && !settings
            .workspaces
            .iter()
            .any(|root| cwd.starts_with(Path::new(root)))
    {
        return Err(ApiError::new(
            "workspace_denied",
            "Working directory restrictions are enabled. Add this directory in Settings or turn off the restriction",
        ));
    }
    Ok(())
}

pub(super) fn validate_overrides(request: &StartTaskRequest) -> Result<(), ApiError> {
    if request
        .model
        .as_deref()
        .is_some_and(|value| !crate::models::valid_override(value))
        || request
            .reasoning_effort
            .as_deref()
            .is_some_and(|value| !crate::models::valid_override(value))
    {
        return Err(ApiError::new(
            "invalid_request",
            "Model and reasoning effort must be 1 to 256 bytes long and contain no control characters",
        ));
    }
    Ok(())
}

pub(super) fn validate_override_capabilities(
    request: &StartTaskRequest,
    cli_id: CliId,
) -> Result<(), ApiError> {
    if request.reasoning_effort.is_some() && !crate::adapters::supports_reasoning_override(cli_id) {
        return Err(ApiError::new(
            "unsupported_capability",
            "This CLI does not support per-task reasoning effort. Omit reasoning_effort",
        ));
    }
    if request.model.is_some() && !crate::adapters::supports_model_override(cli_id) {
        return Err(ApiError::new(
            "unsupported_model_override",
            "This CLI entry point does not support model overrides",
        ));
    }
    Ok(())
}

pub(super) fn validate_capabilities(
    config: &CliConfig,
    request: &StartTaskRequest,
    origin: &Origin,
) -> Result<(), ApiError> {
    validate_cli_permissions(config)?;
    if config.id == CliId::Deepseek
        && let Some(previous) = origin.previous_turn()
        && previous.interactive_approval != config.interactive_approval
    {
        let setting = if previous.interactive_approval {
            "Enable"
        } else {
            "Disable"
        };
        return Err(ApiError::new(
            "deepseek_channel_mismatch",
            format!(
                "{setting} interactive approval for DeepSeek to resume this session, or start a new session or handoff with the current setting"
            ),
        ));
    }
    if request.output_schema.is_some() && !crate::adapters::supports_output_schema(config) {
        return Err(ApiError::new(
            "unsupported_capability",
            if config.interactive_approval {
                "This CLI cannot enforce output_schema during interactive approval. Omit output_schema or choose a compatible CLI"
            } else {
                "This CLI does not support output_schema"
            },
        ));
    }
    if !config.enabled {
        return Err(ApiError::new("cli_unavailable", "This CLI is disabled"));
    }
    Ok(())
}

pub(super) fn apply_model_defaults(
    config: &mut CliConfig,
    request: &mut StartTaskRequest,
    origin: &Origin,
) -> Result<(), ApiError> {
    if config.id == CliId::Zcode && origin.previous_turn().is_some() {
        config.model = None;
        config.reasoning_effort = None;
    } else {
        config.model = request.model.clone().or_else(|| config.model.take());
        request.reasoning_effort = request
            .reasoning_effort
            .take()
            .or_else(|| config.reasoning_effort.clone());
    }
    crate::adapters::validate_model_settings(
        config.id,
        config.model.as_deref(),
        request.reasoning_effort.as_deref(),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WorktreePolicy {
    Reuse,
    Original,
    Explicit,
    DefaultIfCommitted,
}

pub(super) fn worktree_policy(
    origin: &Origin,
    worktree: Option<bool>,
    default_worktree: bool,
    permission: PermissionMode,
) -> WorktreePolicy {
    match origin {
        Origin::New => match worktree {
            Some(true) => WorktreePolicy::Explicit,
            None if default_worktree && permission == PermissionMode::AllowEdits => {
                WorktreePolicy::DefaultIfCommitted
            }
            _ => WorktreePolicy::Original,
        },
        _ if origin.workspace_source().is_some() => WorktreePolicy::Reuse,
        _ => WorktreePolicy::Original,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn legacy_turn() -> TaskRecord {
        serde_json::from_str(include_str!(
            "../../../../core/tests/fixtures/legacy-task.json"
        ))
        .unwrap()
    }

    fn request() -> StartTaskRequest {
        serde_json::from_value(json!({"cli_id":"codex","cwd":"/workspace","prompt":"run"})).unwrap()
    }

    fn cli(id: CliId, permission: PermissionMode) -> CliConfig {
        let mut config = Settings::default()
            .clis
            .into_iter()
            .find(|cli| cli.id == id)
            .unwrap();
        config.permission = permission;
        config
    }

    fn handoff_info() -> TaskHandoff {
        serde_json::from_value(json!({
            "source_task_id": "source",
            "source_session_id": "source-session",
            "source_cli_id": "codex",
            "workspace": "source",
            "include_prompt": false,
            "include_output": false,
            "include_changes": false
        }))
        .unwrap()
    }

    fn preset(cli_id: CliId, permission: Option<PermissionMode>) -> AgentConfig {
        AgentConfig {
            id: AgentId("agt_rules".into()),
            name: "Rules".into(),
            cli_id,
            enabled: true,
            description: None,
            model: None,
            reasoning_effort: None,
            permission,
            worktree: None,
            instructions: None,
        }
    }

    #[test]
    fn permission_precedence_preserves_handoff_and_fallback() {
        use PermissionMode::{AllowEdits, ReadOnly};
        let mut task = legacy_turn();
        task.permission = Some(ReadOnly);
        let mut input = ResolvedTaskInput::context_summary(CliId::Codex);
        input.agent_permission = Some(AllowEdits);
        input.agent_fallback_reason = Some(AgentFallbackReason::Deleted);
        let fallback = Origin::Resume(Box::new(task.clone()));
        let handoff = Origin::Handoff(Box::new(task), handoff_info(), false);
        for (origin, requested, expected, source) in [
            (
                &handoff,
                Some(AllowEdits),
                AllowEdits,
                PermissionSource::Request,
            ),
            (&handoff, None, ReadOnly, PermissionSource::HandoffDefault),
            (
                &fallback,
                Some(AllowEdits),
                AllowEdits,
                PermissionSource::Request,
            ),
            (&fallback, None, ReadOnly, PermissionSource::ResumeFallback),
            (&Origin::New, None, AllowEdits, PermissionSource::Agent),
        ] {
            let mut config = cli(CliId::Codex, AllowEdits);
            config.auto_review = true;
            config.codex_sandbox = CodexSandboxConfig {
                network_access: true,
                writable_roots: vec!["/private-workspace".into()],
            };
            let context = resolve_permissions(&mut config, requested, &input, origin, 17).unwrap();
            assert_eq!(context.source, source);
            assert_eq!(context.configured, AllowEdits);
            assert_eq!(context.settings_revision, 17);
            assert_eq!(config.permission, expected);
            assert_eq!(context.auto_review, expected == AllowEdits);
            if expected == ReadOnly {
                assert_eq!(config.codex_sandbox, CodexSandboxConfig::default());
            }
        }
    }

    #[test]
    fn resume_without_agent_fallback_uses_current_defaults() {
        use PermissionMode::{AllowEdits, ReadOnly};
        let mut previous = legacy_turn();
        previous.permission = Some(ReadOnly);
        let mut agent = preset(CliId::Codex, Some(AllowEdits));
        previous.agent_id = Some(agent.id.clone());
        agent.instructions = Some("Only on the first turn".into());
        let origin = Origin::Resume(Box::new(previous));
        let settings = Settings {
            agents: vec![agent.clone()],
            ..Settings::default()
        };
        let input = ResolvedTaskInput::resolve(&mut request(), &origin, &settings).unwrap();
        assert_eq!(input.agent_id, Some(agent.id));
        assert!(input.agent_fallback_reason.is_none());
        assert!(input.instructions.is_none());
        let mut config = cli(CliId::Codex, AllowEdits);
        let context = resolve_permissions(&mut config, None, &input, &origin, 2).unwrap();
        assert_eq!(context.previous_permission, Some(ReadOnly));
        assert_eq!(context.source, PermissionSource::Agent);
        assert_eq!(config.permission, AllowEdits);

        let mut settings = settings;
        settings.agents[0].permission = None;
        let input = ResolvedTaskInput::resolve(&mut request(), &origin, &settings).unwrap();
        let context = resolve_permissions(&mut config, None, &input, &origin, 3).unwrap();
        assert_eq!(context.source, PermissionSource::Settings);
        assert_eq!(config.permission, AllowEdits);
    }

    #[test]
    fn legacy_missing_permission_does_not_imply_read_only() {
        let mut previous = legacy_turn();
        previous.agent_id = Some(preset(CliId::Codex, None).id);
        let origin = Origin::Resume(Box::new(previous));
        let input =
            ResolvedTaskInput::resolve(&mut request(), &origin, &Settings::default()).unwrap();
        assert_eq!(
            input.agent_fallback_reason,
            Some(AgentFallbackReason::Deleted)
        );
        let mut config = cli(CliId::Codex, PermissionMode::AllowEdits);
        let context = resolve_permissions(&mut config, None, &input, &origin, 2).unwrap();
        assert_eq!(context.previous_permission, None);
        assert_eq!(context.source, PermissionSource::Settings);
        assert_eq!(config.permission, PermissionMode::AllowEdits);
    }

    #[test]
    fn agent_permission_never_exceeds_the_cli_limit() {
        let agent = preset(CliId::Codex, Some(PermissionMode::AllowEdits));
        let mut request = request();
        request.cli_id = None;
        request.agent_id = Some(agent.id.clone());
        let settings = Settings {
            agents: vec![agent],
            ..Settings::default()
        };
        let input = ResolvedTaskInput::resolve(&mut request, &Origin::New, &settings).unwrap();
        let mut config = cli(CliId::Codex, PermissionMode::ReadOnly);
        let error = resolve_permissions(&mut config, None, &input, &Origin::New, 1).unwrap_err();
        assert_eq!(error.code, "permission_escalation_denied");
        let context = resolve_permissions(
            &mut config,
            Some(PermissionMode::ReadOnly),
            &input,
            &Origin::New,
            1,
        )
        .unwrap();
        assert_eq!(context.source, PermissionSource::Request);
        assert_eq!(config.permission, PermissionMode::ReadOnly);
    }

    #[test]
    fn handoff_resume_cannot_inherit_previous_write_permission() {
        let mut previous = legacy_turn();
        previous.permission = Some(PermissionMode::AllowEdits);
        previous.handoff = Some(handoff_info());
        let origin = Origin::Resume(Box::new(previous));
        let mut config = cli(CliId::Codex, PermissionMode::AllowEdits);
        let input = ResolvedTaskInput::context_summary(CliId::Codex);
        let context = resolve_permissions(&mut config, None, &input, &origin, 1).unwrap();
        assert_eq!(
            context.previous_permission,
            Some(PermissionMode::AllowEdits)
        );
        assert_eq!(context.source, PermissionSource::HandoffDefault);
        assert_eq!(config.permission, PermissionMode::ReadOnly);
    }

    #[test]
    fn zcode_resume_distinguishes_explicit_and_preset_overrides() {
        let mut agent = preset(CliId::Zcode, None);
        agent.model = Some("preset-model".into());
        agent.reasoning_effort = Some("high".into());
        let mut previous = legacy_turn();
        previous.cli_id = CliId::Zcode;
        previous.agent_id = Some(agent.id.clone());
        let origin = Origin::Resume(Box::new(previous));
        let settings = Settings {
            agents: vec![agent.clone()],
            ..Settings::default()
        };
        let mut request = request();
        request.cli_id = Some(CliId::Zcode);
        let input = ResolvedTaskInput::resolve(&mut request, &origin, &settings).unwrap();
        assert_eq!(input.agent_id, Some(agent.id));
        assert_eq!((request.model, request.reasoning_effort), (None, None));
        for (model, effort) in [(Some("explicit"), None), (None, Some("high"))] {
            request.model = model.map(str::to_owned);
            request.reasoning_effort = effort.map(str::to_owned);
            let error = ResolvedTaskInput::resolve(&mut request, &origin, &settings)
                .err()
                .unwrap();
            assert_eq!(error.code, "unsupported_capability");
            assert!(error.message.contains("ZCode resumes with the session"));
        }
    }

    #[test]
    fn worktree_policy_preserves_explicit_and_default_choices() {
        use PermissionMode::{AllowEdits, ReadOnly};
        use WorktreePolicy::{DefaultIfCommitted, Explicit, Original};

        for (worktree, default_worktree, permission, expected) in [
            (Some(true), false, ReadOnly, Explicit),
            (Some(false), true, AllowEdits, Original),
            (None, true, AllowEdits, DefaultIfCommitted),
            (None, true, ReadOnly, Original),
            (None, false, AllowEdits, Original),
        ] {
            assert_eq!(
                worktree_policy(&Origin::New, worktree, default_worktree, permission),
                expected
            );
        }
    }

    #[test]
    fn worktree_policy_preserves_source_and_original_directories() {
        use WorktreePolicy::{Original, Reuse};

        let task = legacy_turn();
        let mut original = handoff_info();
        original.workspace = HandoffWorkspace::Original;
        for (origin, expected) in [
            (Origin::Resume(Box::new(task.clone())), Reuse),
            (
                Origin::Handoff(Box::new(task.clone()), handoff_info(), false),
                Reuse,
            ),
            (Origin::Handoff(Box::new(task), original, false), Original),
        ] {
            assert_eq!(
                worktree_policy(&origin, None, true, PermissionMode::AllowEdits),
                expected
            );
        }
    }

    #[test]
    fn capability_checks_preserve_configured_error_order() {
        let mut request = request();
        request.output_schema = Some(json!({"type":"object"}));
        let mut config = cli(CliId::Deepseek, PermissionMode::AllowEdits);
        config.enabled = false;
        let mut previous = legacy_turn();
        previous.interactive_approval = true;
        let origin = Origin::Resume(Box::new(previous));
        assert_eq!(
            validate_capabilities(&config, &request, &origin)
                .unwrap_err()
                .code,
            "deepseek_channel_mismatch"
        );
        config.interactive_approval = true;
        let error = validate_capabilities(&config, &request, &origin).unwrap_err();
        assert_eq!(error.code, "unsupported_capability");
        assert!(error.message.contains("output_schema"));
        request.output_schema = None;
        assert_eq!(
            validate_capabilities(&config, &request, &origin)
                .unwrap_err()
                .code,
            "cli_unavailable"
        );
    }
}
