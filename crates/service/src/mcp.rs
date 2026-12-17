use crate::manager::TaskManager;
use pivor_client::ServiceClient;
use pivor_core::*;
use rmcp::{
    ErrorData as McpError, RoleServer, ServerHandler,
    handler::server::{
        router::tool::ToolRouter,
        tool::{InputResponses as ToolInputResponses, RequestState, ToolCallContext},
        wrapper::Parameters,
    },
    model::*,
    service::{NotificationContext, RequestContext},
    tool, tool_router,
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

mod approvals;
mod evidence;
mod responses;
use evidence::RecentConnections;
use responses::{ResponseMode, TaskInput, View};

#[cfg(all(test, unix))]
mod tests;

struct PromptPreset {
    name: &'static str,
    description: &'static str,
    required: &'static str,
    optional: &'static str,
    task: &'static str,
}

const PROMPTS: &[PromptPreset] = &[
    PromptPreset {
        name: "code-review",
        description: "Read-only code review",
        required: "target",
        optional: "focus",
        task: "Review the specified target without editing files. List reproducible findings by severity, with file locations, impact, and supporting evidence.",
    },
    PromptPreset {
        name: "second-opinion",
        description: "Independent review or evaluation",
        required: "topic",
        optional: "context",
        task: "Independently verify the assumptions and evidence. Explain your conclusions, key trade-offs, and open questions. Include any findings that differ from the lead agent's assessment and explain why.",
    },
    PromptPreset {
        name: "bug-triage",
        description: "Bug investigation and root cause analysis",
        required: "symptom",
        optional: "scope",
        task: "Identify the conditions that reproduce the issue, locate the relevant code, and use the evidence to narrow down the root cause. Include steps to verify your findings.",
    },
];

#[derive(Default)]
struct WaitProgress {
    sequence: u32,
    last_state: Option<(TaskState, Option<u32>)>,
    count: u32,
}

impl WaitProgress {
    fn update(&mut self, task: &TaskRecord) -> Option<String> {
        let state = (task.state, task.queue_position);
        let changed = self.last_state.replace(state) != Some(state);
        let mut step = None;
        for event in &task.events {
            if event.sequence > self.sequence {
                self.sequence = event.sequence;
                if let Some(latest) = event.steps.last() {
                    step = Some(latest);
                }
            }
        }
        if task.state == TaskState::Running
            && let Some(step) = step
        {
            let title: String = step
                .title
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .filter(|character| !character.is_control())
                .take(160)
                .collect();
            if !title.is_empty() {
                return Some(format!("Running: {title}"));
            }
        }
        changed.then(|| match state {
            (TaskState::Queued, Some(position)) => format!("Queued (position {position})"),
            (TaskState::Queued, None) => "Queued".into(),
            (TaskState::Starting, _) => "Starting".into(),
            (TaskState::Running, _) => "Running".into(),
            (TaskState::WaitingInput, _) => "Waiting for approval".into(),
            (TaskState::Cancelling, _) => "Cancelling".into(),
            (TaskState::Succeeded, _) => "Completed".into(),
            (TaskState::Failed, _) => "Failed".into(),
            (TaskState::Cancelled, _) => "Cancelled".into(),
            (TaskState::Interrupted, _) => "Interrupted".into(),
        })
    }

    async fn notify(
        &mut self,
        task: &TaskRecord,
        token: &ProgressToken,
        context: &RequestContext<RoleServer>,
    ) -> bool {
        if let Some(message) = self.update(task) {
            self.count += 1;
            return context
                .peer
                .notify_progress(
                    ProgressNotificationParam::new(token.clone(), f64::from(self.count))
                        .with_message(message),
                )
                .await
                .is_ok();
        }
        true
    }
}

pub const MCP_TOOL_NAMES: &[&str] = &[
    "cli_list",
    "cli_models",
    "agent_list",
    "session_list",
    "session_get",
    "task_start",
    "task_resume",
    "task_handoff",
    "task_status",
    "task_wait",
    "task_result",
    "task_cancel",
];

pub fn tools_match_contract(tools: &[Tool]) -> bool {
    tools.len() == MCP_TOOL_NAMES.len()
        && MCP_TOOL_NAMES
            .iter()
            .all(|name| tools.iter().any(|tool| tool.name == *name))
}

pub fn agent_list_matches_contract(value: serde_json::Value) -> bool {
    let Ok(agents) = serde_json::from_value::<Vec<AgentStatus>>(value) else {
        return false;
    };
    let mut ids = std::collections::HashSet::new();
    agents.iter().all(|agent| {
        let id = &agent.agent_id.0;
        !id.is_empty()
            && !id.chars().any(|c| c.is_whitespace() || c.is_control())
            && ids.insert(id)
            && CliId::ALL.contains(&agent.cli_id)
    })
}

#[derive(Clone)]
pub enum Backend {
    Local(TaskManager),
    Remote(ServiceClient),
}

#[derive(Clone)]
pub struct PivorMcp {
    backend: Backend,
    tool_router: ToolRouter<Self>,
    nested: bool,
    forms: Arc<Mutex<approvals::Forms>>,
    connection_source: McpConnectionEvent,
    peer_client_name: Arc<Mutex<Option<String>>>,
    recent_connections: Arc<RecentConnections>,
}

fn result(value: Result<impl serde::Serialize, ApiError>) -> Result<CallToolResult, McpError> {
    Ok(match value {
        Ok(value) => CallToolResult::structured(
            serde_json::to_value(value)
                .map_err(|_| McpError::internal_error("Could not encode the result", None))?,
        ),
        Err(error) => CallToolResult::structured_error(serde_json::json!(error)),
    })
}

#[tool_router]
impl PivorMcp {
    pub fn new(backend: Backend) -> Self {
        Self::with_history(backend, Default::default())
    }

    fn with_history(backend: Backend, recent_connections: Arc<RecentConnections>) -> Self {
        let transport = match &backend {
            Backend::Local(_) => "http",
            Backend::Remote(_) => "stdio",
        };
        let connection_source = McpConnectionEvent {
            client_id: None,
            client_name: String::new(),
            client_version: String::new(),
            transport: transport.into(),
            config_key: None,
        };
        Self {
            backend,
            tool_router: Self::tool_router(),
            forms: Default::default(),
            nested: std::env::var_os("PIVOR_PARENT_TASK_ID").is_some(),
            connection_source,
            peer_client_name: Arc::new(Mutex::new(None)),
            recent_connections,
        }
    }

    fn caller_label(&self) -> Option<String> {
        if let Some(client_id) = self.connection_source.client_id {
            return Some(client_id.display_name().into());
        }
        self.peer_client_name
            .lock()
            .ok()
            .and_then(|name| name.clone())
    }

    fn prepare_dispatch(&self, caller: &mut Option<String>) -> Result<(), ApiError> {
        if self.nested {
            return Err(ApiError::new(
                "nested_dispatch_denied",
                "Pivor subtasks cannot dispatch further Pivor tasks",
            ));
        }
        if caller.is_none() {
            *caller = self.caller_label();
        }
        Ok(())
    }

    pub fn with_client(mut self, client_id: Option<CliId>) -> Self {
        self.connection_source.client_id = client_id;
        if client_id.is_some() {
            let command = std::env::current_exe().unwrap_or_default();
            let args: Vec<String> = std::env::args_os()
                .skip(1)
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            self.connection_source.config_key = Some(crate::connections::server_key(
                &serde_json::json!({"command":command,"args":args}),
            ));
        }
        self
    }

    async fn task_view(&self, id: &str, query: TaskQuery) -> Result<TaskRecord, ApiError> {
        let kind = Some(TaskKind::Standard);
        match &self.backend {
            Backend::Local(manager) => {
                manager
                    .with_service_log(manager.task_view(id, query, kind))
                    .await
            }
            Backend::Remote(client) => client.task_view_with_kind(id, &query, kind).await,
        }
    }

    async fn wait_task(&self, request: &WaitTaskRequest) -> Result<TaskRecord, ApiError> {
        let kind = Some(TaskKind::Standard);
        match &self.backend {
            Backend::Local(manager) => {
                manager
                    .with_service_log(manager.wait(
                        &request.task_id,
                        request.timeout_secs.unwrap_or(50),
                        kind,
                    ))
                    .await
            }
            Backend::Remote(client) => client.wait_with_kind(request, kind).await,
        }
    }

    async fn wait_with_progress(
        &self,
        request: &WaitTaskRequest,
        token: ProgressToken,
        context: &RequestContext<RoleServer>,
    ) -> Result<TaskRecord, ApiError> {
        let wait = self.wait_task(request);
        tokio::pin!(wait);
        let mut interval = tokio::time::interval(Duration::from_millis(150));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut progress = WaitProgress::default();
        loop {
            let poll = async {
                interval.tick().await;
                let query = TaskQuery {
                    after_sequence: Some(progress.sequence),
                    ..Default::default()
                };
                self.task_view(&request.task_id, query).await
            };
            let update = tokio::select! {
                settled = &mut wait => {
                    if let Ok(task) = &settled {
                        progress.notify(task, &token, context).await;
                    }
                    return settled;
                }
                update = poll => update,
            };
            if let Ok(task) = update
                && !progress.notify(&task, &token, context).await
            {
                return wait.await;
            }
        }
    }

    #[tool(
        description = "List configured CLIs and their capabilities. available means tasks can be attempted. startup_checking means the version check is still running. Task submission waits for that same check. startup_timeout_secs means the check timed out. Only a successful check sets startup_verified. model_override and reasoning_override indicate whether overrides are supported. reasoning_efforts is cached from the last query and may be empty before the first query. Use cli_models to get the CLI's current models and effort levels. Hermes is disabled by default and supports neither read-only tasks nor gateway task cancellation. Each CLI manages its own authentication. output_schema indicates whether the CLI supports structured output constraints.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn cli_list(&self) -> Result<CallToolResult, McpError> {
        result(match &self.backend {
            Backend::Local(manager) => manager.with_service_log(manager.clis()).await,
            Backend::Remote(client) => client.clis().await,
        })
    }

    #[tool(
        description = "List enabled named agents, their CLI, preferences and availability. An empty list is valid. Match a requested name or role and pass its agent_id alone to task_start or task_handoff. Report unavailable_reason if unavailable. Omit model and reasoning_effort to use the preset. has_instructions indicates a private first-turn prefix.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn agent_list(&self) -> Result<CallToolResult, McpError> {
        result(match &self.backend {
            Backend::Local(manager) => manager.with_service_log(manager.agents()).await,
            Backend::Remote(client) => client.agents().await,
        })
    }

    #[tool(
        description = "Query the configured CLI for models and reasoning effort levels without starting tasks or changing global CLI settings. The optional model ID requests effort levels on demand for CLIs that support this lookup, currently DeepSeek Harness. Other CLIs ignore model. DeepSeek's catalog and discovered effort levels share a five-minute in-memory cache. Set refresh=true to refresh cached discovery results. If model_list_supported is false, enter a model ID or a supported CLI alias manually. Login, network, or version issues return retryable errors.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn cli_models(
        &self,
        Parameters(request): Parameters<CliModelsRequest>,
    ) -> Result<CallToolResult, McpError> {
        result(match &self.backend {
            Backend::Local(manager) => manager.with_service_log(manager.cli_models(request)).await,
            Backend::Remote(client) => client.cli_models(&request).await,
        })
    }

    #[tool(
        description = "Find CLI sessions managed by Pivor. Filter by absolute cwd, cli_id and the first turn's agent_id. All filters must match, including after an agent fallback. Use query to search the initial user prompt. Sessions are sorted by the most recently created turn. limit defaults to 20 and has a maximum of 50. If next_cursor is present, reuse the same filters for the next page. Returns the stable session id, title, latest_task_id, and state. External CLI sessions are excluded. In a new chat, find the session here and verify it with session_get. Use task_resume when the latest turn has ended and has a native session ID.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn session_list(
        &self,
        Parameters(request): Parameters<ListSessionsRequest>,
    ) -> Result<CallToolResult, McpError> {
        result(match &self.backend {
            Backend::Local(manager) => {
                manager
                    .with_service_log(manager.sessions(request, TaskKind::Standard))
                    .await
            }
            Backend::Remote(client) => client.sessions(&request).await,
        })
    }

    #[tool(
        description = "Get session information by stable session_id, including any handoff source, first-turn agent_id and agent_name, and chronological turn summaries with each actual agent and any agent_fallback_reason. limit defaults to 20 and has a maximum of 50. Use next_cursor to fetch the next page and task_result to page through task output. Before resuming, check latest_task_id, state, and has_native_session. task_resume requires a finished turn and a native session ID. A catalog entry does not guarantee the CLI's native session still exists.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn session_get(
        &self,
        Parameters(request): Parameters<GetSessionRequest>,
    ) -> Result<CallToolResult, McpError> {
        result(match &self.backend {
            Backend::Local(manager) => {
                manager
                    .with_service_log(manager.session(request, TaskKind::Standard))
                    .await
            }
            Backend::Remote(client) => client.session(&request).await,
        })
    }

    #[tool(
        description = "Start a new session with exactly one target. Use agent_id from agent_list for a named agent or cli_id from cli_list for a direct CLI. Agent instructions are applied once. The combined input is limited to 64 KiB. Returns a task ID immediately and may include a local wait_command that requires no network. cwd must be an absolute path to an existing directory. With working directory restrictions enabled, it must be within an allowed directory. Registration is otherwise optional. If worktree is omitted, use the agent preference. If both are unset and the global default is enabled, tasks that allow edits in Git repositories with at least one commit use a separate worktree. Other tasks use the original directory. worktree: true requires a worktree and returns invalid_worktree if one cannot be created. worktree: false uses the original directory. Session lookup uses the original cwd, while isolated worktrees let write tasks in the same repository run concurrently. task_resume reuses the worktree. Explicit model, reasoning_effort and permission override agent preferences, followed by Pivor CLI settings and native defaults. Stay within the CLI permission limit. Use a unique idempotency_key per operation and reuse it for retries. Optional timeout_secs overrides the saved inactivity timeout for this turn (1..=86400 seconds). Omit it to use the saved setting (default 1800 seconds, can be disabled). Each stdout or stderr output event resets it. There is no hard limit on total task duration. Conflicting write tasks in the same or nested directories are queued. Separate worktrees can run concurrently. Optional files must refer to files within the task directory or worktree. Pass output_schema only if the CLI advertises support. Prefer response_mode=compact for a receipt with permission and workspace information."
    )]
    async fn task_start(
        &self,
        Parameters(input): Parameters<TaskInput<StartTaskRequest>>,
    ) -> Result<CallToolResult, McpError> {
        let TaskInput {
            response_mode,
            mut request,
        } = input;
        if let Err(error) = self.prepare_dispatch(&mut request.caller) {
            return result(Err::<TaskRecord, _>(error));
        }
        self.dispatched(
            response_mode,
            match &self.backend {
                Backend::Local(manager) => manager.with_service_log(manager.start(request)).await,
                Backend::Remote(client) => client.start(&request).await,
            },
            View::Start,
        )
    }

    #[tool(
        description = "Get the task state and recent events. Use after_sequence to return only retained events with a sequence greater than the highest one already read. Disconnecting the client does not cancel the task. Prefer response_mode=compact for step summaries only. Pass next_after_sequence as after_sequence. has_more indicates pending summaries and events_gap indicates lost history.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn task_status(
        &self,
        Parameters(input): Parameters<TaskInput<TaskStatusRequest>>,
    ) -> Result<CallToolResult, McpError> {
        let TaskInput {
            response_mode,
            request,
        } = input;
        let task = self
            .task_view(
                &request.task_id,
                TaskQuery {
                    after_sequence: request.after_sequence,
                    ..Default::default()
                },
            )
            .await;
        response_mode.respond(task, View::Status(request.after_sequence.unwrap_or(0)))
    }

    #[tool(
        description = "Resume the latest finished task by task_id only. Omit cli_id and agent_id. Reuse the original CLI, native session, cwd and worktree. A removed worktree returns worktree_missing. Current agent preferences apply without repeating role instructions. If the agent was disabled, deleted or rebound, agent_fallback_reason explains the switch to current CLI defaults for this and subsequent turns. The fallback turn preserves read_only if previously read_only and permission is omitted. Explicit model and reasoning_effort override this turn's defaults where supported. ZCode retains native settings. Optional timeout_secs overrides the saved inactivity timeout for this turn (1..=86400 seconds). Omit it to use the saved setting (default 1800 seconds, can be disabled). Each stdout or stderr output event resets it. There is no hard limit on total task duration. Set task_id to the id returned for the latest turn and reuse the same idempotency_key for retries. For sessions created by task_handoff, permission defaults to read_only on every turn. A missing native session ID or a busy session returns an error without starting a new session. Prefer wait_command when available, or call task_wait and task_result. Set files and output_schema for this turn as needed. Set read_only explicitly for continued reviews. Prefer response_mode=compact to compare permission with previous_permission."
    )]
    async fn task_resume(
        &self,
        Parameters(input): Parameters<TaskInput<ResumeTaskRequest>>,
    ) -> Result<CallToolResult, McpError> {
        let TaskInput {
            response_mode,
            mut request,
        } = input;
        if let Err(error) = self.prepare_dispatch(&mut request.caller) {
            return result(Err::<TaskRecord, _>(error));
        }
        self.dispatched(
            response_mode,
            match &self.backend {
                Backend::Local(manager) => manager.with_service_log(manager.resume(request)).await,
                Backend::Remote(client) => client.resume(&request).await,
            },
            View::Resume,
        )
    }

    #[tool(
        description = "Start an independent session for review or continuation. Pass source_task_id (the latest finished turn), a new prompt and exactly one target, agent_id from agent_list or cli_id from cli_list. Agents on the same CLI can hand off to each other. Only the target agent's role instructions are applied, once. include_prompt shares only the source user prompt. No native session ID is needed or transferred. workspace defaults to source, sharing the live working directory including any managed worktree. Choose original explicitly for the original cwd without that worktree. The target can read workspace files and may send content to its provider. With user authorization, enable include_prompt for user prompts, include_output for answers, or include_steps for key CLI actions. history_scope defaults to turn. Use session for the first and up to five recent turns through the source, or chain for up to three linked sessions within each hop's sharing settings. session and chain require at least one of include_prompt, include_output or include_steps. Omit the new options for the legacy single-turn preview (4 KiB prompt, 8 KiB output). include_changes adds the Git baseline and up to 32 paths at execution time. include_diff_stats adds tracked line counts and binary markers and requires include_changes. Both Git options require workspace source. Sharing options default to false. This session and its resumes default to read_only even for an agent configured to allow edits. Set permission to allow_edits explicitly on each authorized write turn if the target allows it. Use a unique idempotency_key and reuse it on retries. Optional timeout_secs overrides the saved inactivity timeout for this turn (1..=86400 seconds). Omit it to use the saved setting (default 1800 seconds, can be disabled). Other task options follow task_start. Wait for the new task id with wait_command when available or task_wait, then retrieve task_result. Prefer response_mode=compact for a receipt with source_task_id and permission."
    )]
    async fn task_handoff(
        &self,
        Parameters(input): Parameters<TaskInput<HandoffTaskRequest>>,
    ) -> Result<CallToolResult, McpError> {
        let TaskInput {
            response_mode,
            mut request,
        } = input;
        if let Err(error) = self.prepare_dispatch(&mut request.caller) {
            return result(Err::<TaskRecord, _>(error));
        }
        self.dispatched(
            response_mode,
            match &self.backend {
                Backend::Local(manager) => manager.with_service_log(manager.handoff(request)).await,
                Backend::Remote(client) => client.handoff(&request).await,
            },
            View::Handoff,
        )
    }

    #[tool(
        description = "Wait up to 50 seconds for task completion or human approval. If a form fails, retry task_wait once with the same task_id. If that fails or waiting_input is returned, ask the user to review the pending request in Pivor desktop. Continue with the same task_id. Never answer a form on the user’s behalf. A wait timeout leaves the task running. Include progressToken in MCP metadata to receive progress notifications. Prefer response_mode=compact for state and next without output. Use task_result when finished."
    )]
    async fn task_wait(
        &self,
        Parameters(input): Parameters<TaskInput<WaitTaskRequest>>,
        context: RequestContext<RoleServer>,
        RequestState(state): RequestState,
        ToolInputResponses(answers): ToolInputResponses,
    ) -> Result<CallToolResponse, McpError> {
        let TaskInput {
            response_mode,
            request,
        } = input;
        if (state.is_some() || answers.is_some())
            && let Err(error) = self.task_view(&request.task_id, TaskQuery::default()).await
        {
            return response_mode
                .respond(Err(error), View::Wait)
                .map(Into::into);
        }
        self.answer_form(&request.task_id, state, answers).await?;
        let mut task = match context.meta.get_progress_token() {
            Some(token) => self.wait_with_progress(&request, token, &context).await,
            None => self.wait_task(&request).await,
        };
        if let Ok(record) = &task
            && record.pending_approval().is_some()
        {
            if let Some(form) = self.review(record, &context).await? {
                return Ok(form);
            }
            task = self.task_view(&request.task_id, TaskQuery::default()).await;
        }
        response_mode.respond(task, View::Wait).map(Into::into)
    }

    #[tool(
        description = "Get task output, errors, and exit status. Returns up to 64 KiB of output by default. Optional offset and limit page through UTF-8 bytes. limit ranges from 1 to 65536 bytes. Use output_next_offset as the next offset until the field is omitted. Only succeeded indicates task success. For completed tasks with output_schema, validation reports valid, invalid, missing, or truncated independently of execution state and output paging. Use response_mode=compact for output and diagnostics only (default page 8 KiB). output_incomplete is true for known missing content, null when unknown. Check output_next_offset independently.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    async fn task_result(
        &self,
        Parameters(input): Parameters<TaskInput<TaskResultRequest>>,
    ) -> Result<CallToolResult, McpError> {
        let TaskInput {
            response_mode,
            request,
        } = input;
        let task = self
            .task_view(
                &request.task_id,
                TaskQuery {
                    offset: request.offset,
                    limit: request
                        .limit
                        .or_else(|| (response_mode == ResponseMode::Compact).then_some(8192)),
                    ..Default::default()
                },
            )
            .await;
        response_mode.respond(task, View::Result)
    }

    #[tool(
        description = "Cancel a queued or running task. cancelling means the managed CLI process tree is being stopped. cancelled means cleanup is complete. For a running Hermes task, Pivor disconnects the CLI and marks it interrupted. The gateway task may still be running. Check Hermes and use /stop if needed. Prefer response_mode=compact for state and next. Check Hermes if warning is hermes_stop_unconfirmed."
    )]
    async fn task_cancel(
        &self,
        Parameters(input): Parameters<TaskInput<TaskIdRequest>>,
    ) -> Result<CallToolResult, McpError> {
        let TaskInput {
            response_mode,
            request,
        } = input;
        let kind = Some(TaskKind::Standard);
        response_mode.respond(
            match &self.backend {
                Backend::Local(manager) => {
                    manager
                        .with_service_log(manager.cancel(&request.task_id, kind))
                        .await
                }
                Backend::Remote(client) => client.cancel_with_kind(&request.task_id, kind).await,
            },
            View::Cancel,
        )
    }
}

impl ServerHandler for PivorMcp {
    async fn discover(
        &self,
        context: RequestContext<RoleServer>,
    ) -> Result<DiscoverResult, McpError> {
        self.record_request(&context).await;
        Ok(DiscoverResult::from_server_info(
            self.supported_protocol_versions().into_owned(),
            self.get_info(),
        ))
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        self.record_request(&context).await;
        Ok(ListToolsResult::with_all_items(self.tool_router.list_all())
            .with_ttl_ms(0)
            .with_cache_scope(CacheScope::Public))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tool_router.get(name).cloned()
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let info = self.request_client(&context);
        let response = self
            .tool_router
            .call(ToolCallContext::new(self, request, context))
            .await?;
        if let Some(info) = info {
            self.record_client(&info).await;
        }
        Ok(response)
    }

    async fn list_prompts(
        &self,
        _: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, McpError> {
        self.record_request(&context).await;
        Ok(ListPromptsResult::with_all_items(
            PROMPTS
                .iter()
                .map(|preset| {
                    Prompt::new(
                        preset.name,
                        Some(preset.description),
                        Some(vec![
                            PromptArgument::new(preset.required).with_required(true),
                            PromptArgument::new(preset.optional).with_required(false),
                        ]),
                    )
                })
                .collect(),
        ))
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, McpError> {
        let preset = PROMPTS
            .iter()
            .find(|preset| preset.name == request.name)
            .ok_or_else(|| McpError::invalid_params("Unknown collaboration preset", None))?;
        let arguments = request.arguments.unwrap_or_default();
        let value = |name: &str| {
            arguments
                .get(name)
                .map(|value| {
                    value.as_str().map(str::trim).ok_or_else(|| {
                        McpError::invalid_params(format!("Parameter {name} must be a string"), None)
                    })
                })
                .transpose()
        };
        let required = value(preset.required)?
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                McpError::invalid_params(
                    format!("Missing required parameter {}", preset.required),
                    None,
                )
            })?;
        let mut prompt = format!(
            "For a named agent, have the lead agent call agent_list and use its available agent_id. For a direct CLI, use cli_list and select an available cli_id. Pass exactly one target ID and omit model and reasoning_effort unless explicitly requested. For an authorized independent review of a finished Pivor task, use task_handoff with the latest source_task_id, chosen target ID and review prompt. Share prior content only with the user's authorization. For a new task, use task_start. Prefer permission: read_only and pass relevant files from the working directory via files. Give the CLI the instructions below, then have the lead agent verify and summarize the result.\n\n{}\n{}: {required}",
            preset.task, preset.required
        );
        if let Some(optional) = value(preset.optional)?.filter(|value| !value.is_empty()) {
            prompt.push_str(&format!("\n{}: {optional}", preset.optional));
        }
        self.record_request(&context).await;
        Ok(
            GetPromptResult::new(vec![PromptMessage::new_text(Role::User, prompt)])
                .with_description(preset.description)
                .into(),
        )
    }

    async fn on_initialized(&self, context: NotificationContext<RoleServer>) {
        if !self.tracks_connections() {
            return;
        }
        let Some(info) = context.peer.peer_info() else {
            return;
        };
        let peer_name = info.client_info.name.trim();
        if !peer_name.is_empty()
            && let Ok(mut slot) = self.peer_client_name.lock()
        {
            *slot = Some(peer_name.chars().take(64).collect());
        }
        self.save_connection(&info.client_info).await;
    }

    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().enable_prompts().build())
            .with_server_info(Implementation::from_build_env())
            .with_instructions("Pivor delegates tasks to installed local CLIs. For a named agent call agent_list and use the matching available agent_id. Report unavailable_reason if unavailable. For a direct CLI use cli_list and its cli_id. Pass exactly one target ID to task_start or task_handoff. Omit model and reasoning_effort to use presets. Use task_wait and task_result to get the result. For task_start, set cwd to an absolute path to an existing directory. Registration is optional unless working directory restrictions are enabled, in which case cwd must be within an allowed directory. Use session_list to find a previous session by working directory, CLI, agent_id or initial prompt. Call session_get(session_id) to verify the turns and latest task ID. Use task_resume with the latest finished task ID alone to continue the native session. Check agent_fallback_reason if the preset became unavailable. For an authorized independent review or transfer, use task_handoff with source_task_id, one target and prompt. Handoffs and their resumes default to read_only. This opens a new session and shares the current workspace by default. Each operation returns a new task ID. Use a unique idempotency_key for each operation and reuse it on retries. CLIs use their own logins. Manage settings through the Pivor UI or CLI. Tasks can edit files, so delegate according to the user's intent and avoid assigning the same files to multiple CLIs at once.")
    }
}
