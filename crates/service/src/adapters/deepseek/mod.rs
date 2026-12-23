pub(super) mod approval;
pub(crate) mod catalog;
pub(crate) mod model;
mod permission;

use super::{
    CommandResume, EvidencePolicy, ParsedOutput, PreparedCommand, ResolvedSettings, TurnEvidence,
    invalid_mcp_config, mcp_conflict,
};
use crate::executables::{ExecutableEnvironment, StartupCheck};
use crate::files::RuntimeFileKind;
use model::{ModelRoute, effective_selection};
use pivor_core::{
    ApiError, CliConfig, CliId, DeepseekSandboxSummary, PermissionMode, StartTaskRequest,
    TaskRecord, TaskState,
};
use serde_json::json;
use serde_yaml_ng::Value;
use std::{
    path::{Path, PathBuf},
    str::FromStr,
};
use tokio::process::Command;
use yaml_edit::{Document, Mapping, Sequence, YamlFile};

const ENTRY_ID: &str = "pivor-mcp";
const SERVER_PLUGIN: &str = "@deepseek-ai/dsh-mcp-client";
const LEGACY_SERVER_PLUGIN: &str = "@deepseek-ai/dsh-mcp-manager/server";
const PLUGIN_VERSION: &str = env!("CARGO_PKG_VERSION");
const SKILL_TEMPLATE: &str = include_str!("SKILL.md");
const LOCAL_CREDENTIALS_PLUGIN: &str = "@deepseek-ai/dsh-credentials-local";
const AUTO_REVIEW_PLUGIN: &str = "@deepseek-ai/dsh-experimental-auto-review";
const AUTO_REVIEW_MIN_VERSION: &str = "0.3.0-rc.4";
pub(crate) const UNCONFIRMED_STOP_CODE: &str = "deepseek_stop_unconfirmed";
pub(crate) const UNCONFIRMED_STOP: super::UnconfirmedExecution = super::UnconfirmedExecution {
    disconnect_message: "Harness did not confirm that an approved operation stopped. It may still be running",
    resume_message: "Harness did not confirm that an approved operation in the previous turn stopped. Confirm the operation has stopped before starting a new task",
};

pub(crate) fn record_unconfirmed_stop(task: &mut TaskRecord) {
    let failure = unconfirmed_stop_failure(task.error.take());
    task.state = TaskState::Interrupted;
    task.error = Some(failure.message.clone());
    task.failure = Some(failure);
}

pub(crate) fn unconfirmed_stop_failure(error: Option<String>) -> pivor_core::TaskFailure {
    let message = UNCONFIRMED_STOP.disconnect_message;
    let message = match error {
        Some(error) => format!("{error}. {message}"),
        None => message.into(),
    };
    pivor_core::TaskFailure {
        source: pivor_core::TaskFailureSource::Service,
        category: pivor_core::TaskFailureCategory::Interrupted,
        message,
        http_status: None,
        code: Some(UNCONFIRMED_STOP_CODE.into()),
    }
}

const MODEL_ENTRIES: [&str; 7] = [
    "agent-default-model",
    "llm-deepseek",
    "llm-deepseek-account",
    "llm-pi-ai",
    "credentials",
    "authorization",
    "deepseek-account",
];

#[derive(Clone, Copy)]
enum RuntimeProfile<'a> {
    Headless {
        resuming: bool,
        load_auto: bool,
        add_dirs: bool,
    },
    AcpDiscovery {
        isolation_dir: &'a Path,
    },
    AcpExecution,
}

impl RuntimeProfile<'_> {
    fn name(self) -> &'static str {
        match self {
            Self::Headless { .. } => "headless",
            Self::AcpDiscovery { .. } | Self::AcpExecution => "acp",
        }
    }
}

#[cfg(all(test, unix))]
async fn write_runtime_config(
    data_dir: &Path,
    executable: &Path,
    environment: &ExecutableEnvironment,
    cwd: &Path,
) -> Result<(tempfile::TempPath, ResolvedSettings), ApiError> {
    let config = pivor_core::Settings::default()
        .clis
        .into_iter()
        .find(|config| config.id == CliId::Deepseek)
        .unwrap();
    write_runtime_config_with_overrides(data_dir, executable, environment, cwd, &config, None, None)
        .await
}

pub(crate) async fn write_runtime_config_with_overrides(
    data_dir: &Path,
    executable: &Path,
    environment: &ExecutableEnvironment,
    cwd: &Path,
    config: &CliConfig,
    effort_override: Option<&str>,
    resume: Option<CommandResume<'_>>,
) -> Result<(tempfile::TempPath, ResolvedSettings), ApiError> {
    let load_auto = super::auto_review_enabled(config)
        || resume.is_some_and(|session| session.deepseek_restore_auto);
    if load_auto {
        let version = environment.check_startup(CliId::Deepseek, executable).await;
        let minimum: semver::Version = AUTO_REVIEW_MIN_VERSION.parse().unwrap();
        if !matches!(version, Ok(StartupCheck::Verified(Some(version)))
            if version.parse::<semver::Version>().is_ok_and(|version| version >= minimum))
        {
            return Err(runtime_error(format!(
                "Harness native automatic review requires a verified dsh {AUTO_REVIEW_MIN_VERSION} or later"
            )));
        }
    }
    write_profile_config(
        data_dir,
        executable,
        environment,
        cwd,
        RuntimeProfile::Headless {
            resuming: resume.is_some(),
            load_auto,
            add_dirs: !writable_roots(config).is_empty(),
        },
        config.model.as_deref(),
        effort_override,
    )
    .await
}

async fn write_profile_config(
    data_dir: &Path,
    executable: &Path,
    environment: &ExecutableEnvironment,
    cwd: &Path,
    profile: RuntimeProfile<'_>,
    model_override: Option<&str>,
    effort_override: Option<&str>,
) -> Result<(tempfile::TempPath, ResolvedSettings), ApiError> {
    let web = export_configuration(executable, environment, cwd, "web").await?;
    let target = export_configuration(executable, environment, cwd, profile.name()).await?;
    let (contents, settings) =
        runtime_config(&web, &target, profile, model_override, effort_override)?;
    let patch = RuntimeFileKind::ConfigurationPatch
        .write(data_dir, &contents)
        .map_err(crate::internal)?;
    Ok((patch, settings))
}

async fn export_configuration(
    executable: &Path,
    environment: &ExecutableEnvironment,
    cwd: &Path,
    profile: &str,
) -> Result<Vec<u8>, ApiError> {
    let (stdout, stderr) = environment
        .configuration_output(
            pivor_core::CliId::Deepseek,
            executable,
            &["--profile", profile, "--dump-config"],
            cwd,
        )
        .await
        .map_err(|reason| {
            runtime_error(format!(
                "Could not export Harness {profile} configuration: {reason}"
            ))
        })?;
    let diagnostics = String::from_utf8_lossy(&stderr);
    let configuration_diagnostics = configuration_diagnostics(&diagnostics)
        .take(4)
        .collect::<Vec<_>>()
        .join("\n");
    if !configuration_diagnostics.is_empty() {
        return Err(runtime_error(format!(
            "Harness {profile} reported configuration diagnostics: {}. Check the profile with --dump-config in Harness",
            configuration_diagnostics
                .chars()
                .take(2048)
                .collect::<String>()
        )));
    }
    if !diagnostics.trim().is_empty() {
        crate::service_log::record(
            pivor_core::ServiceLogLevel::Warn,
            "service/deepseek",
            "Harness configuration export emitted runtime diagnostics",
            Some(format!(
                "profile={profile} | {}",
                diagnostics.chars().take(1024).collect::<String>()
            )),
        );
    }
    Ok(stdout)
}

fn configuration_diagnostics(diagnostics: &str) -> impl Iterator<Item = &str> {
    diagnostics.lines().filter(|line| {
        let line = line.trim_start();
        line.starts_with("dsh:") || line.starts_with("patch:")
    })
}

fn runtime_error(message: impl Into<String>) -> ApiError {
    ApiError::new("deepseek_config_error", message)
}

fn runtime_config(
    web: &[u8],
    target: &[u8],
    profile: RuntimeProfile<'_>,
    model_override: Option<&str>,
    effort_override: Option<&str>,
) -> Result<(Vec<u8>, ResolvedSettings), ApiError> {
    let model_override = model_override.map(ModelRoute::parse).transpose()?;
    let profile_name = profile.name();
    let web_values: Vec<Value> =
        serde_yaml_ng::from_slice(web).map_err(|_| invalid_export("web"))?;
    let target_values: Vec<Value> =
        serde_yaml_ng::from_slice(target).map_err(|_| invalid_export(profile_name))?;
    let web_document = configuration_document(web, "web")?;
    let web_sequence = web_document
        .as_sequence()
        .ok_or_else(|| invalid_export("web"))?;
    let result = Document::from_str("[]\n").map_err(crate::internal)?;
    let sequence = result
        .as_sequence()
        .ok_or_else(|| invalid_export(profile_name))?;

    let (_, default) = profile_entry(&web_values, "web", "agent-default-model")?;
    let web_route = web_model_route(default)?;
    let web_effort = ["reasoningEffort", "reasoning_effort"]
        .into_iter()
        .filter_map(|key| default["config"][key].as_str())
        .map(str::trim)
        .find(|value| !value.is_empty());
    let effort_override = effort_override
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let selection = effective_selection(
        &web_route,
        web_effort.filter(|_| {
            !matches!(profile, RuntimeProfile::Headless { resuming: true, .. })
                || model_override.is_none()
        }),
        model_override.as_ref(),
        effort_override,
    );

    for id in MODEL_ENTRIES {
        let (index, source) = profile_entry(&web_values, "web", id)?;
        let (_, target) = profile_entry(&target_values, profile_name, id)?;
        if source["name"] != target["name"] {
            return Err(runtime_error(format!(
                "Harness Web and {profile_name} use different plugins for {id}. Align their model provider plugins in Harness"
            )));
        }
        let mapping = web_sequence
            .get(index)
            .and_then(|node| node.as_mapping().cloned())
            .ok_or_else(|| invalid_export("web"))?;
        if id == "agent-default-model" && !matches!(profile, RuntimeProfile::AcpExecution) {
            let config = entry_config(&mapping, "web")?;
            if *selection.route != web_route {
                set_model_route(&config, selection.route);
            }
            config.remove("reasoning_effort");
            match selection.reasoning_effort {
                Some(effort)
                    if effort_override.is_some()
                        || source["config"]["reasoningEffort"].as_str() != Some(effort) =>
                {
                    config.set("reasoningEffort", effort);
                }
                None => {
                    config.remove("reasoningEffort");
                }
                _ => {}
            }
        } else if source.get("config").is_none() {
            entry_config(&mapping, "web")?;
        }
        if id == "credentials" && matches!(profile, RuntimeProfile::AcpDiscovery { .. }) {
            if source["name"].as_str() != Some(LOCAL_CREDENTIALS_PLUGIN)
                || ["path", "dshHome"]
                    .iter()
                    .any(|key| !source["config"][*key].is_null())
            {
                return Err(crate::models::query_error(
                    "The Harness model query requires the built-in credentials plugin and its default path",
                ));
            }
            entry_config(&mapping, "web")?.set("watch", false);
        }
        if matches!(id, "credentials" | "authorization" | "deepseek-account")
            || source.get("disabled").is_none()
        {
            mapping.set("disabled", false);
        }
        sequence.push(mapping);
    }
    match profile {
        RuntimeProfile::AcpDiscovery { isolation_dir } => {
            append_acp_discovery_entries(
                &sequence,
                target,
                &target_values,
                &web_route,
                isolation_dir,
            )?;
        }
        RuntimeProfile::AcpExecution => {
            append_acp_execution_entries(&sequence, target, &target_values, &web_route)?;
        }
        RuntimeProfile::Headless {
            load_auto,
            add_dirs,
            ..
        } => {
            append_headless_permissions(&sequence, target, &target_values, load_auto, add_dirs)?;
        }
    }
    let settings = ResolvedSettings::new(Some(&selection.route.id()), selection.reasoning_effort);
    Ok((result.to_string().into_bytes(), settings))
}

fn append_headless_permissions(
    patch: &Sequence,
    headless: &[u8],
    values: &[Value],
    load_auto: bool,
    add_dirs: bool,
) -> Result<(), ApiError> {
    let has_entry = |id| values.iter().any(|entry| entry["id"] == id);
    let checked_entry = |id, name| {
        let (index, entry) = profile_entry(values, "headless", id)?;
        if entry["name"] != name
            || !matches!(entry.get("disabled"), None | Some(Value::Bool(false)))
        {
            return Err(runtime_error(format!(
                "Harness headless requires an enabled, compatible {id} plugin ({name})"
            )));
        }
        Ok((index, entry))
    };
    if load_auto || add_dirs {
        checked_entry("headless-startup", "@deepseek-ai/dsh-headless/startup")?;
        checked_entry("headless-runner", "@deepseek-ai/dsh-headless")?;
    }
    if load_auto {
        checked_entry("approval", "@deepseek-ai/dsh-user-approval")?;
        append_auto_review(patch, values)?;
        if has_entry("hmr") {
            let entry = Document::from_str("{id: hmr, disabled: true}").map_err(crate::internal)?;
            patch.push(
                entry
                    .as_mapping()
                    .ok_or_else(|| invalid_export("headless"))?,
            );
        }
    }
    if has_entry("permission") || load_auto || add_dirs {
        let (_, permission) = checked_entry("permission", "@deepseek-ai/dsh-permission-presets")?;
        let presets = &permission["config"]["presets"];
        for name in ["read-only", "workspace-write"] {
            if presets[name]["sandbox"] != name {
                return Err(runtime_error(format!(
                    "Harness headless requires the {name} permission preset with sandbox: {name}"
                )));
            }
        }
    }
    if has_entry("sandbox-policy") || add_dirs {
        let (index, _) = checked_entry("sandbox-policy", "@deepseek-ai/dsh-sandbox-policy")?;
        let document = configuration_document(headless, "headless")?;
        let mapping = document
            .as_sequence()
            .and_then(|entries| entries.get(index))
            .and_then(|node| node.as_mapping().cloned())
            .ok_or_else(|| invalid_export("headless"))?;
        let sandbox = entry_config(&mapping, "headless")?;
        let roots = if add_dirs {
            "{roots: !!js ctx.headlessStartup.additionalWritableRoots}"
        } else {
            "{roots: []}"
        };
        let roots = Document::from_str(roots).map_err(crate::internal)?;
        sandbox.set(
            "additionalWritableRoots",
            roots
                .as_mapping()
                .and_then(|map| map.get("roots"))
                .ok_or_else(|| invalid_export("headless"))?,
        );
        patch.push(mapping);
    }
    Ok(())
}

fn append_auto_review(patch: &Sequence, values: &[Value]) -> Result<(), ApiError> {
    let mut matches = values
        .iter()
        .filter(|entry| entry["id"] == "auto-review" || entry["name"] == AUTO_REVIEW_PLUGIN);
    if let Some(entry) = matches.next() {
        if matches.next().is_some()
            || entry["id"] != "auto-review"
            || entry["name"] != AUTO_REVIEW_PLUGIN
            || !matches!(entry.get("disabled"), None | Some(Value::Bool(false)))
        {
            return Err(runtime_error(
                "Harness headless has a disabled or incompatible native auto-review plugin",
            ));
        }
    } else {
        let insert = Document::from_str(&format!(
            "{{insert: [{{id: auto-review, name: '{AUTO_REVIEW_PLUGIN}'}}]}}"
        ))
        .map_err(crate::internal)?;
        patch.push(
            insert
                .as_mapping()
                .ok_or_else(|| invalid_export("headless"))?,
        );
    }
    Ok(())
}

fn append_acp_execution_entries(
    patch: &Sequence,
    acp: &[u8],
    values: &[Value],
    web_route: &ModelRoute,
) -> Result<(), ApiError> {
    let document = configuration_document(acp, "acp")?;
    let entries = document
        .as_sequence()
        .ok_or_else(|| invalid_export("acp"))?;
    let shell = if cfg!(windows) { "pwsh" } else { "bash" };
    let sandbox_shell = format!("{shell}-sandbox");
    let tool_shell = format!("tool-{shell}");
    let checked_entry = |id: &str, name: &str| {
        let (index, entry) = profile_entry(values, "acp", id)?;
        let mapping = entries
            .get(index)
            .and_then(|node| node.as_mapping().cloned())
            .ok_or_else(|| invalid_export("acp"))?;
        let enabled = match entry.get("disabled") {
            None | Some(Value::Bool(false)) => true,
            _ if id == sandbox_shell || id == tool_shell => {
                mapping.get("disabled").is_some_and(|node| {
                    node.as_tagged().is_some_and(|tag| {
                        tag.tag().as_deref() == Some("!!js")
                            && tag.as_string().as_deref()
                                == Some(if cfg!(windows) {
                                    "process.platform !== 'win32'"
                                } else {
                                    "process.platform === 'win32'"
                                })
                    })
                })
            }
            _ => false,
        };
        if !enabled || entry["name"].as_str() != Some(name) {
            return Err(runtime_error(format!(
                "Harness ACP requires an enabled, compatible {id} plugin ({name})"
            )));
        }
        Ok((mapping, entry))
    };
    let native_plugins = [
        (
            "tool-executor-native",
            "@deepseek-ai/dsh-tool-executor-native",
        ),
        (
            "tool-registry-native",
            "@deepseek-ai/dsh-tool-registry-native",
        ),
    ];
    let mut native_entries = values.iter().filter(|entry| {
        native_plugins
            .iter()
            .any(|(id, name)| entry["id"] == *id || entry["name"] == *name)
    });
    let native_entry = native_entries
        .next()
        .filter(|_| native_entries.next().is_none());
    let (id, name) = native_plugins
        .into_iter()
        .find(|(id, _)| native_entry.is_some_and(|entry| entry["id"] == *id))
        .ok_or_else(|| {
            runtime_error(
                "Harness ACP must export exactly one tool-executor-native or tool-registry-native entry with its matching plugin name",
            )
        })?;
    checked_entry(id, name)?;
    if values
        .iter()
        .any(|entry| entry["id"] == "tool-working-directory")
    {
        let working_directory = Document::from_str("{id: tool-working-directory, disabled: true}")
            .map_err(crate::internal)?;
        patch.push(
            working_directory
                .as_mapping()
                .ok_or_else(|| invalid_export("acp"))?,
        );
    }
    for (id, name) in [
        ("acp-app-startup", "acp-app"),
        ("sandbox", "sandbox-local"),
        ("subprocess", "subprocess-local"),
        ("fs-sandbox", "fs-sandbox"),
        ("tool-fs", "tool-fs"),
        ("shell-env", "shell-env"),
        (&sandbox_shell, &sandbox_shell),
        (&tool_shell, &tool_shell),
    ] {
        checked_entry(id, &format!("@deepseek-ai/dsh-{name}"))?;
    }
    for (id, name) in [
        ("acp", "acp"),
        ("session-persistence-jsonl", "session-persistence-jsonl"),
        ("storage-json", "storage-json"),
        ("sandbox-policy", "sandbox-policy"),
        ("approval", "user-approval"),
        ("permission", "permission-presets"),
    ] {
        let (mapping, entry) = checked_entry(id, &format!("@deepseek-ai/dsh-{name}"))?;
        let config = entry_config(&mapping, "acp")?;
        match id {
            "acp" => {
                set_model_route(&config, web_route);
                let inject = Document::from_str("[acpAppStartup, credentials, deepseekAccount]")
                    .map_err(crate::internal)?;
                mapping.set(
                    "inject",
                    inject.as_sequence().ok_or_else(|| invalid_export("acp"))?,
                );
            }
            "session-persistence-jsonl" | "storage-json" => {
                let root = if id == "session-persistence-jsonl" {
                    "{root: !!js dshHomePath('pivor-acp-v1/sessions')}"
                } else {
                    "{root: !!js dshHomePath('pivor-acp-v1/storages')}"
                };
                let doc = Document::from_str(root).map_err(crate::internal)?;
                let root = doc
                    .as_mapping()
                    .and_then(|map| map.get("root"))
                    .ok_or_else(|| invalid_export("acp"))?;
                config.set("root", root);
            }
            "sandbox-policy" => {
                let doc = Document::from_str(
                    "{workspaceRoot: !!js process.cwd(), additionalWritableRoots: []}",
                )
                .map_err(crate::internal)?;
                let fields = doc.as_mapping().ok_or_else(|| invalid_export("acp"))?;
                config.set("mode", "read-only");
                for key in ["workspaceRoot", "additionalWritableRoots"] {
                    config.set(key, fields.get(key).ok_or_else(|| invalid_export("acp"))?);
                }
            }
            "approval" => config.set("policy", "ask"),
            "permission" => {
                let presets = config.get_mapping("presets").ok_or_else(|| {
                    runtime_error("Harness ACP permission plugin must export its presets")
                })?;
                for preset in ["read-only", "workspace-write"] {
                    let value = &entry["config"]["presets"][preset];
                    if value["sandbox"] != preset || value["approval"] != "ask" {
                        return Err(runtime_error(format!(
                            "Harness ACP requires the {preset} permission preset with approval: ask"
                        )));
                    }
                }
                for key in entry["config"]["presets"]
                    .as_mapping()
                    .ok_or_else(|| invalid_export("acp"))?
                    .keys()
                {
                    let key = key.as_str().ok_or_else(|| invalid_export("acp"))?;
                    if !matches!(key, "read-only" | "workspace-write") {
                        presets.remove(key);
                    }
                }
                config.set("defaultPreset", "read-only");
            }
            _ => unreachable!(),
        }
        patch.push(mapping);
    }
    Ok(())
}

fn append_acp_discovery_entries(
    patch: &Sequence,
    acp: &[u8],
    values: &[Value],
    web_route: &ModelRoute,
    isolation_dir: &Path,
) -> Result<(), ApiError> {
    let document = configuration_document(acp, "acp")?;
    let entries = document
        .as_sequence()
        .ok_or_else(|| invalid_export("acp"))?;
    for (id, plugin_name, storage_directory) in [
        ("acp", Some("@deepseek-ai/dsh-acp"), None),
        (
            "session-persistence-jsonl",
            Some("@deepseek-ai/dsh-session-persistence-jsonl"),
            Some("sessions"),
        ),
        (
            "storage-json",
            Some("@deepseek-ai/dsh-storage-json"),
            Some("storages"),
        ),
        ("session-query-sqlite", None, None),
        ("session-title-llm", None, None),
    ] {
        let (index, entry) = profile_entry(values, "acp", id)?;
        if plugin_name.is_some_and(|name| entry["name"].as_str() != Some(name)) {
            return Err(runtime_error(format!(
                "Harness acp uses an incompatible plugin for {id}"
            )));
        }
        let mapping = entries
            .get(index)
            .and_then(|node| node.as_mapping().cloned())
            .ok_or_else(|| invalid_export("acp"))?;
        match (id, storage_directory) {
            ("acp", _) => {
                if entry["disabled"].as_bool() == Some(true) {
                    return Err(runtime_error("The Harness ACP plugin is disabled"));
                }
                set_model_route(&entry_config(&mapping, "acp")?, web_route);
                let services = Document::from_str("[acpAppStartup, credentials, deepseekAccount]")
                    .map_err(crate::internal)?;
                mapping.set(
                    "inject",
                    services
                        .as_sequence()
                        .ok_or_else(|| invalid_export("acp"))?,
                );
            }
            (_, Some(directory)) => {
                let root = isolation_dir.join(directory);
                let root = root.to_str().ok_or_else(|| {
                    runtime_error("The Harness ACP isolation path must be valid UTF-8")
                })?;
                entry_config(&mapping, "acp")?.set("root", root);
            }
            _ => mapping.set("disabled", true),
        }
        patch.push(mapping);
    }
    Ok(())
}

fn configuration_document(bytes: &[u8], profile: &str) -> Result<Document, ApiError> {
    Document::from_str(std::str::from_utf8(bytes).map_err(|_| invalid_export(profile))?)
        .map_err(|_| invalid_export(profile))
}

fn invalid_export(profile: &str) -> ApiError {
    runtime_error(format!(
        "Invalid Harness {profile} configuration export. Check the profile in Harness"
    ))
}

fn profile_entry<'a>(
    entries: &'a [Value],
    profile: &str,
    id: &str,
) -> Result<(usize, &'a Value), ApiError> {
    let mut matches = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry["id"].as_str() == Some(id));
    let entry = matches
        .next()
        .filter(|_| matches.next().is_none())
        .ok_or_else(|| {
            runtime_error(format!(
                "Harness {profile} must export exactly one {id} entry"
            ))
        })?;
    if entry.1["name"]
        .as_str()
        .is_none_or(|name| name.trim().is_empty())
    {
        return Err(runtime_error(format!(
            "Harness {profile} must export a plugin name for {id}"
        )));
    }
    Ok(entry)
}

fn entry_config(entry: &Mapping, profile: &str) -> Result<Mapping, ApiError> {
    if !entry.contains_key("config") {
        let empty = Document::from_str("{}\n").map_err(crate::internal)?;
        entry.set(
            "config",
            empty.as_mapping().ok_or_else(|| invalid_export(profile))?,
        );
    }
    entry
        .get_mapping("config")
        .ok_or_else(|| invalid_export(profile))
}

fn web_model_route(entry: &Value) -> Result<ModelRoute, ApiError> {
    if entry["disabled"].as_bool() == Some(true) {
        return Err(runtime_error(
            "The Harness Web default model plugin is disabled",
        ));
    }
    let required = |key| {
        entry["config"][key]
            .as_str()
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| {
                runtime_error(format!(
                    "Select a default {key} in Harness Web settings before starting a task"
                ))
            })
    };
    ModelRoute::from_parts(required("provider")?, required("model")?).map_err(|error| {
        runtime_error(format!(
            "Invalid Harness Web default model route. {}",
            error.message
        ))
    })
}

fn set_model_route(config: &Mapping, route: &ModelRoute) {
    config.set("provider", route.provider.as_str());
    config.set("model", route.model.as_str());
}

pub(super) fn native_mode(config: &CliConfig) -> &'static str {
    if config.interactive_approval {
        return "read-only + ask";
    }
    match config.permission {
        PermissionMode::ReadOnly => "read-only",
        PermissionMode::AllowEdits if super::auto_review_enabled(config) => "auto",
        PermissionMode::AllowEdits => "workspace-write",
    }
}

pub(crate) fn uses_writable_roots(config: &CliConfig) -> bool {
    config.id == CliId::Deepseek && native_mode(config) == "workspace-write"
}

fn writable_roots(config: &CliConfig) -> &[String] {
    if uses_writable_roots(config) {
        &config.deepseek_sandbox.writable_roots
    } else {
        &[]
    }
}

pub(crate) fn sandbox_summary(config: &CliConfig) -> Option<DeepseekSandboxSummary> {
    (config.id == CliId::Deepseek).then(|| DeepseekSandboxSummary {
        writable_root_count: writable_roots(config).len() as u32,
    })
}

pub(super) async fn prepare_interactive_command(
    mut command: Command,
    config: &CliConfig,
    task: &StartTaskRequest,
    executable: &Path,
    cwd: &Path,
    environment: &ExecutableEnvironment,
    data_dir: &Path,
) -> Result<PreparedCommand, ApiError> {
    let (patch, resolved_settings) = write_profile_config(
        data_dir,
        executable,
        environment,
        cwd,
        RuntimeProfile::AcpExecution,
        config.model.as_deref(),
        task.reasoning_effort.as_deref(),
    )
    .await?;
    command.args(["--profile", "acp", "--patch"]).arg(&patch);
    Ok(PreparedCommand {
        command,
        temporary_file: Some(patch),
        resolved_settings,
    })
}

pub fn configure_command(
    command: &mut Command,
    config: &CliConfig,
    request: &StartTaskRequest,
    session_id: Option<&str>,
    runtime_config: &Path,
) -> Result<(), ApiError> {
    command
        .args(["--profile", "headless", "--patch"])
        .arg(runtime_config)
        .args(["--json", "--permission-mode"])
        .arg(native_mode(config))
        .args(["--approval-policy", "never"]);
    for root in writable_roots(config) {
        command.args(["--add-dir", root]);
    }
    if let Some(session_id) = session_id {
        command.args(["--session-id", session_id]);
    }
    command.arg("--").arg(&request.prompt);
    Ok(())
}

pub fn ingest_output(output: &mut ParsedOutput, kind: &str, value: &serde_json::Value) {
    if let Some(model) = value["model"].as_str() {
        if let Some(provider) = value["provider"].as_str() {
            if let Ok(route) = ModelRoute::from_parts(provider, model) {
                output.set_resolved_model(Some(&route.id()));
            }
        } else if output.resolved_model.is_none() {
            output.set_resolved_model(Some(model));
        }
    }
    output.set_resolved_reasoning_effort(super::first_nonblank([
        &value["reasoningEffort"],
        &value["reasoning_effort"],
    ]));
    if matches!(kind, "session" | "final") {
        output.set_session_id(value["sessionId"].as_str());
    }
    if kind == "text"
        && let Some(text) = value["text"].as_str()
    {
        output.append_answer(text);
    }
    if kind == "error" {
        if value["message"].as_str().is_some_and(|message| {
            message.starts_with("permission: unknown preset \"auto\"")
                || message
                    == "permission: cannot restore preset \"auto\" without its active integration"
        }) {
            output.report_failure(
                &json!({
                    "code": "deepseek_auto_review_unavailable",
                    "message": "Harness native Auto review did not activate. Check that the official auto-review plugin is installed and enabled for headless execution"
                }),
                "Harness native Auto review did not activate",
            );
        } else {
            output.report_failure(value, "DeepSeek Harness failed");
        }
    }
    if kind == "final" {
        output.completed = true;
        if (value["reason"]["kind"] != "completed" || !value["text"].is_string())
            && (!value["reason"]["error"].is_null() || output.failure.is_none())
        {
            output.report_failure(
                &value["reason"]["error"],
                "DeepSeek Harness did not report a successful final state",
            );
        }
        if let Some(text) = value["text"].as_str() {
            let truncated = output.truncated;
            output.replace_final_answer(text);
            output.truncated |= truncated;
        }
    }
    output.truncated |= value["truncated"] == true;
}

pub(super) const DIRECTORIES: super::DirectoryRule =
    super::DirectoryRule::Profile("DSH_HOME", ".dsh");

pub fn mcp_config_path(home: &Path) -> PathBuf {
    home.join("profiles/web/cordis.patch.yml")
}

pub fn plugin_files(home: &Path) -> Vec<super::PluginFile> {
    vec![super::PluginFile::delegation_skill(
        home.join("skills/pivor/SKILL.md"),
        SKILL_TEMPLATE,
        PLUGIN_VERSION,
        false,
    )]
}

pub fn execution_steps(kind: &str, value: &serde_json::Value) -> Vec<pivor_core::ExecutionStep> {
    use pivor_core::{ExecutionStepKind, ExecutionStepState};
    let id = value["callId"].as_str();
    let step = match kind {
        "tool_call" => super::tool_call_step(
            id,
            value["tool"].as_str(),
            ExecutionStepState::Running,
            [&value["args"], &value["input"], &value["arguments"]],
        ),
        "tool_result" => super::tool_result_step(id, !value["error"].is_null()),
        "text" => super::execution_step(
            id,
            "Response text",
            ExecutionStepState::Information,
            Some(ExecutionStepKind::Message),
            value["text"].as_str(),
        ),
        _ => return Vec::new(),
    };
    vec![step]
}

pub(super) fn handoff_evidence(task: &TaskRecord, policy: &EvidencePolicy) -> TurnEvidence {
    let steps = super::evidence_steps(task, |event| {
        matches!(
            event.kind.as_str(),
            "tool_call" | "tool_result" | "interactive"
        )
    });
    let rpc_code = task
        .failure
        .as_ref()
        .filter(|_| task.interactive_approval)
        .and_then(|failure| failure.code.as_deref())
        .and_then(|code| code.parse().ok());
    let diagnostic = if let Some(code) = rpc_code {
        let failure = approval::rpc_failure(Some(code));
        super::diagnostic(&failure.message, Some(failure.category))
    } else {
        super::task_diagnostic(task)
    };
    let diagnostic = diagnostic.filter(|diagnostic| {
        let message = &diagnostic.message;
        !message.contains("configuration export")
            && !message.contains("reported configuration diagnostics:")
            && !message.starts_with("Could not export Harness ")
            && !message.starts_with("patch:")
            && !(message.starts_with("dsh:") && message.contains("patch:"))
    });
    super::turn_evidence(
        task,
        policy,
        super::output_answer(task, policy, task.state == TaskState::Succeeded),
        super::action_evidence(steps, true),
        diagnostic.into_iter().collect(),
        true,
    )
}

pub fn configured_mcp_command(bytes: &[u8]) -> Option<String> {
    fn find(entries: &[Value]) -> Option<&str> {
        entries.iter().find_map(|entry| {
            let config = &entry["config"];
            if entry["id"].as_str() == Some(ENTRY_ID)
                || config["serverName"].as_str() == Some("pivor")
            {
                return config["command"].as_str();
            }
            config["servers"]["pivor"]["command"]
                .as_str()
                .or_else(|| find(entry["insert"].as_sequence()?))
        })
    }
    let doc: Value = serde_yaml_ng::from_slice(bytes).ok()?;
    find(doc.as_sequence()?).map(str::to_owned)
}

pub fn merge_mcp_config(
    bytes: &[u8],
    server: &serde_json::Value,
    replace: bool,
) -> Result<(Vec<u8>, bool), ApiError> {
    let document = if bytes.is_empty() {
        Value::Sequence(Vec::new())
    } else {
        serde_yaml_ng::from_slice(bytes).map_err(|_| invalid_mcp_config())?
    };
    let patches = document.as_sequence().ok_or_else(invalid_mcp_config)?;
    if patches.iter().any(|patch| !patch.is_mapping()) {
        return Err(invalid_mcp_config());
    }
    let desired = serde_yaml_ng::to_value(json!({
        "serverName": "pivor",
        "transport": "stdio",
        "command": server["command"],
        "args": server["args"],
    }))
    .map_err(crate::internal)?;
    let text = if bytes.is_empty() {
        "[]\n"
    } else {
        std::str::from_utf8(bytes).map_err(|_| invalid_mcp_config())?
    };
    let file = YamlFile::from_str(text).map_err(|_| invalid_mcp_config())?;
    let documents: Vec<_> = file.documents().collect();
    if documents.len() != 1 {
        return Err(invalid_mcp_config());
    }
    let sequence = documents[0].as_sequence().ok_or_else(invalid_mcp_config)?;
    if sequence.len() != patches.len() {
        return Err(invalid_mcp_config());
    }
    let mut matches = Vec::new();
    for (patch, node) in patches.iter().zip(sequence.values()) {
        find_servers(
            patch,
            node.as_mapping().cloned().ok_or_else(invalid_mcp_config)?,
            &mut matches,
        )?;
    }
    if matches.len() > 1 {
        return Err(ApiError::new(
            "invalid_config",
            "The Harness Web profile contains multiple pivor services. Resolve the duplicates in Harness first",
        ));
    }
    if let Some((entry, tree, row)) = matches.pop() {
        if row
            && !matches!(
                entry["name"].as_str(),
                Some(SERVER_PLUGIN | LEGACY_SERVER_PLUGIN)
            )
        {
            return Err(invalid_mcp_config());
        }
        let mut desired = desired;
        if !row {
            desired
                .as_mapping_mut()
                .ok_or_else(invalid_mcp_config)?
                .remove(Value::String("serverName".into()));
        }
        let same = if row {
            entry["name"].as_str() == Some(SERVER_PLUGIN)
                && entry["config"] == desired
                && entry["disabled"].as_bool().is_none_or(|disabled| !disabled)
        } else {
            entry == desired
        };
        if same {
            return Ok((bytes.to_vec(), false));
        }
        if !replace {
            if row && entry["name"].as_str() == Some(LEGACY_SERVER_PLUGIN) {
                return Err(ApiError::new(
                    "mcp_conflict",
                    "Found the legacy @deepseek-ai/dsh-mcp-manager/server plugin. Confirm replacement to upgrade to @deepseek-ai/dsh-mcp-client",
                ));
            }
            return Err(mcp_conflict());
        }
        let replacement =
            Document::from_str(&serde_yaml_ng::to_string(&desired).map_err(crate::internal)?)
                .map_err(|_| invalid_mcp_config())?;
        tree.set(
            if row { "config" } else { "pivor" },
            replacement.as_mapping().ok_or_else(invalid_mcp_config)?,
        );
        if row {
            tree.set("name", SERVER_PLUGIN);
            tree.remove("disabled");
        }
    } else {
        let addition = serde_yaml_ng::to_value(json!({
            "insert": [{
                "id": ENTRY_ID,
                "name": SERVER_PLUGIN,
                "config": desired,
            }],
        }))
        .map_err(crate::internal)?;
        let addition =
            Document::from_str(&serde_yaml_ng::to_string(&addition).map_err(crate::internal)?)
                .map_err(|_| invalid_mcp_config())?;
        sequence.push(addition.as_mapping().ok_or_else(invalid_mcp_config)?);
    }
    Ok((file.to_string().into_bytes(), true))
}

fn find_servers(
    patch: &Value,
    tree: Mapping,
    matches: &mut Vec<(Value, Mapping, bool)>,
) -> Result<(), ApiError> {
    if patch["id"].as_str() == Some(ENTRY_ID)
        || patch["config"]["serverName"].as_str() == Some("pivor")
    {
        matches.push((patch.clone(), tree, true));
        return Ok(());
    }
    if patch["config"]["servers"].get("pivor").is_some() {
        let servers = tree
            .get_mapping("config")
            .and_then(|config| config.get_mapping("servers"))
            .ok_or_else(invalid_mcp_config)?;
        matches.push((patch["config"]["servers"]["pivor"].clone(), servers, false));
        return Ok(());
    }
    if let Some(insert) = patch.get("insert") {
        let values = insert.as_sequence().ok_or_else(invalid_mcp_config)?;
        let nodes = tree.get_sequence("insert").ok_or_else(invalid_mcp_config)?;
        if nodes.len() != values.len() {
            return Err(invalid_mcp_config());
        }
        for (entry, node) in values.iter().zip(nodes.values()) {
            if !entry.is_mapping() {
                return Err(invalid_mcp_config());
            }
            find_servers(
                entry,
                node.as_mapping().cloned().ok_or_else(invalid_mcp_config)?,
                matches,
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
