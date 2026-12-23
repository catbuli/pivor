export const MAX_CONCURRENT_TASKS = 16

export const MAX_ACTIVE_TASKS = 256

export type CliId =
  'codex' | 'antigravity' | 'zcode' | 'deepseek' | 'hermes' | 'claude'

export type AgentId = string

export type PermissionMode = 'read_only' | 'allow_edits'

export type AgentConfig = {
  id: AgentId
  name: string
  description: string | null
  cli_id: CliId
  enabled: boolean
  model: string | null
  reasoning_effort: string | null
  permission: PermissionMode | null
  worktree: boolean | null
  instructions: string | null
}

export type ContextSummaryConfig = {
  enabled: boolean
  cli_id: CliId | null
  model: string | null
  reasoning_effort: string | null
}

export type AgentStatus = {
  agent_id: AgentId
  name: string
  description: string | null
  cli_id: CliId
  available: boolean
  unavailable_reason: string | null
  model: string | null
  reasoning_effort: string | null
  permission: PermissionMode
  permission_limit: PermissionMode
  worktree: boolean | null
  has_instructions: boolean
}

export type AgentFallbackReason = 'disabled' | 'deleted' | 'cli_changed'

export type PermissionSource =
  'request' | 'agent' | 'settings' | 'handoff_default' | 'resume_fallback'

export type CodexSandboxSummary = {
  network_access: boolean
  writable_root_count: number
}

export type AntigravitySandboxSummary = {
  allowed_domain_count: number
  writable_root_count: number
}

export type DeepseekSandboxSummary = { writable_root_count: number }

export type PermissionContext = {
  configured: PermissionMode
  requested: PermissionMode | null
  agent_permission?: PermissionMode
  source: PermissionSource
  settings_revision: number
  native_mode: string | null
  previous_permission?: PermissionMode
  codex_sandbox?: CodexSandboxSummary
  auto_review: boolean
  antigravity_sandbox?: AntigravitySandboxSummary
  deepseek_sandbox?: DeepseekSandboxSummary
}

export type CodexSandboxConfig = {
  network_access: boolean
  writable_roots: Array<string>
}

export type AntigravitySandboxConfig = {
  allowed_domains: Array<string>
  writable_roots: Array<string>
}

export type DeepseekSandboxConfig = { writable_roots: Array<string> }

export type CliConfig = {
  id: CliId
  enabled: boolean
  executable: string
  model: string | null
  reasoning_effort: string | null
  permission: PermissionMode
  interactive_approval: boolean
  auto_review: boolean
  codex_sandbox: CodexSandboxConfig
  antigravity_sandbox: AntigravitySandboxConfig
  deepseek_sandbox: DeepseekSandboxConfig
}

export type Settings = {
  revision: number
  clis: Array<CliConfig>
  agents: Array<AgentConfig>
  context_summary: ContextSummaryConfig
  max_concurrent_tasks: number
  max_active_tasks: number
  task_inactivity_timeout_secs: number | null
  task_inactivity_warning_secs: number | null
  allow_concurrent_directory_writes: boolean
  history_retention_days: number | null
  notifications_enabled: boolean
  restrict_workspaces: boolean
  default_worktree: boolean
  workspaces: Array<string>
}

export type CliAccountAuth = 'zcode_coding_plan'

export type CliCapabilities = {
  account_auth?: CliAccountAuth | null
  structured_output: boolean
  output_schema: boolean
  cancellation: boolean
  resume: boolean
  interactive_approval: boolean
  auto_review: boolean
  model_override: boolean
  reasoning_override: boolean
  reasoning_efforts: Array<string>
}

export type CliStatus = {
  config: CliConfig
  available: boolean
  startup_checking: boolean
  startup_verified: boolean
  startup_timeout_secs?: number | null
  resolved_path: string | null
  bundled_app?: string | null
  detail: string
  capabilities: CliCapabilities
}

export type CliModelsRequest = {
  cli_id: CliId
  refresh: boolean
  model?: string | null
}

export type DiscoverCliModelsRequest = {
  cli_id: CliId
  executable: string
  refresh: boolean
  model?: string | null
}

export type CliLoginRequest = {
  cli_id: CliId
  resolved_path: string
  provider: string | null
}

export type CliLoginResult = { model: string | null }

export type CliAccountRequest = { cli_id: CliId; resolved_path: string }

export type CliModel = {
  id: string
  name: string
  reasoning_efforts: Array<string>
  default_reasoning_effort: string | null
  reasoning_efforts_known?: boolean | null
}

export type CliModelCatalog = {
  cli_id: CliId
  models: Array<CliModel>
  default_model: string | null
  reasoning_efforts: Array<string>
  model_override: boolean
  reasoning_override: boolean
  model_list_supported: boolean
  detail: string
}

export type ExecutableDiscoveryMode = 'full' | 'list' | 'check'

export type DiscoverExecutablesRequest = {
  cli_id: CliId
  executable: string
  mode: ExecutableDiscoveryMode
}

export type DiscoverySource =
  'explicit_path' | 'shell_path' | 'service_path' | 'common_dir' | 'platform'

export type ExecutableCandidate = {
  path: string
  discovered_via?: DiscoverySource | null
  bundled_app?: string | null
  version?: string | null
  startup_checking: boolean
  startup_verified: boolean
  startup_timeout_secs?: number | null
  detail: string
}

export type ExecutableCandidates = {
  resolved_path: string | null
  preferred_path?: string | null
  candidates: Array<ExecutableCandidate>
  truncated: boolean
}

export type McpCheckItemState =
  'ready' | 'outdated' | 'conflict' | 'missing' | 'invalid'

export type McpCheckItem = {
  id: string
  label: string
  state: McpCheckItemState
  path: string | null
  detail: string
}

export type LocationSource =
  'service_env' | 'login_shell' | 'default' | 'isolated' | 'native' | 'invalid'

export type TargetReviewReason = 'different_roots' | 'custom_unverified'

export type McpLocations = {
  execution_root: string | null
  execution_source: LocationSource
  target_source: LocationSource
  review_reason: TargetReviewReason | null
}

export type McpClientStatus = {
  id: CliId
  detected: boolean
  executable: string | null
  config_path: string
  mcp_command?: string | null
  other_mcp_command?: string | null
  locations?: McpLocations | null
  revision: string
  state: string
  detail: string
  items: Array<McpCheckItem>
  tracks_client: boolean
  config_key: string | null
  diagnostics: McpDiagnostics
}

export type McpDiagnostics = {
  protocol: McpProtocolCheck | null
  connection: McpConnectionRecord | null
  task: TaskVerification | null
}

export type McpProtocolCheck = {
  checked_at: string
  passed: boolean
  detail: string
}

export type McpConnectionEvent = {
  client_id: CliId | null
  client_name: string
  client_version: string
  transport: string
  config_key: string | null
}

export type McpConnectionRecord = {
  event: McpConnectionEvent
  connected_at: string
}

export type TaskVerification = {
  task_id: string
  state: TaskState
  finished_at: string
  error: string | null
}

export type DiagnoseMcpRequest = {
  target_cli_id: CliId
  expected_revision: string
}

export type InstallMcpRequest = {
  target_cli_id: CliId
  expected_revision: string
  replace: boolean
  confirm_target: boolean
}

export type InstallMcpResult = {
  client: McpClientStatus
  changed: boolean
  backup_path: string | null
}

export type TaskState =
  | 'queued'
  | 'starting'
  | 'running'
  | 'waiting_input'
  | 'cancelling'
  | 'succeeded'
  | 'failed'
  | 'cancelled'
  | 'interrupted'

export type TaskKind = 'standard' | 'context_summary'

export type ContextSummaryStatus =
  'pending' | 'summarized' | 'fallback' | 'skipped' | 'aborted'

export type ContextSummaryReason =
  | 'disabled'
  | 'unconfigured'
  | 'below_threshold'
  | 'unsupported_capability'
  | 'capacity_unavailable'
  | 'unavailable'
  | 'execution_failed'
  | 'invalid_output'
  | 'insufficient_reduction'
  | 'timeout'
  | 'cancelled'
  | 'interrupted'

export type ContextSummaryOrigin = {
  source_task_id: string
  target_task_id: string
}

export type QueueWaitReason =
  'capacity' | 'directory_conflict' | 'context_summary'

export type TaskStreamNotice = {
  kind: 'inactivity'
  cli_id: CliId
  inactive_secs: number
}

export type TaskStreamEvent = {
  task_id: string
  session_id: string
  kind: TaskKind
  state: TaskState
  updated_at: string
  sequence: number | null
  summary_status?: ContextSummaryStatus
  queue_wait_reason?: QueueWaitReason
  notice?: TaskStreamNotice
}

export type TaskDiffFile = {
  path: string
  status: string
  additions: number
  deletions: number
}

export type TaskDiffSummary = {
  available: boolean
  detail: string | null
  branch: string | null
  files: Array<TaskDiffFile>
  diff: string
  truncated: boolean
}

export type SessionWorktreeStatus = {
  exists: boolean
  branch: string | null
  main_cwd: string
  main_head: string
  uncommitted_changes: boolean
  ahead_commits: number | null
  merge_command: string | null
  merge_hint: string | null
  cleanup_blocked: string | null
  can_delete_branch: boolean
}

export type CleanupWorktreeRequest = {
  force?: boolean
  delete_branch?: boolean
}

export type StartTaskRequest = {
  cli_id?: CliId
  agent_id?: AgentId
  cwd: string
  worktree?: boolean | null
  prompt: string
  files?: Array<string> | null
  output_schema?: Record<string, unknown> | null
  idempotency_key: string | null
  timeout_secs: number | null
  model?: string | null
  reasoning_effort?: string | null
  permission?: PermissionMode | null
  caller?: string | null
}

export type HandoffWorkspace = 'source' | 'original'

export type HandoffHistoryScope = 'turn' | 'session' | 'chain'

export type HandoffTaskRequest = {
  source_task_id: string
  cli_id?: CliId
  agent_id?: AgentId
  prompt: string
  workspace?: HandoffWorkspace
  include_prompt?: boolean
  include_output?: boolean
  include_changes?: boolean
  history_scope?: HandoffHistoryScope
  include_steps?: boolean
  include_diff_stats?: boolean
  files?: Array<string>
  output_schema?: Record<string, unknown>
  idempotency_key?: string
  timeout_secs?: number
  model?: string
  reasoning_effort?: string
  permission?: PermissionMode
  caller?: string
}

export type TaskHandoff = {
  source_task_id: string
  source_session_id: string
  source_cli_id: CliId
  source_agent_id?: AgentId
  source_agent_name?: string
  workspace: HandoffWorkspace
  include_prompt: boolean
  include_output: boolean
  include_changes: boolean
  history_scope: HandoffHistoryScope
  include_steps: boolean
  include_diff_stats: boolean
  worktree_owner_session_id?: string
  summary_task_id?: string
  summary_status?: ContextSummaryStatus
  summary_reason?: ContextSummaryReason
}

export type ResumeTaskRequest = {
  task_id: string
  prompt: string
  files?: Array<string> | null
  output_schema?: Record<string, unknown> | null
  idempotency_key: string | null
  timeout_secs: number | null
  model?: string | null
  reasoning_effort?: string | null
  permission?: PermissionMode | null
  caller?: string | null
}

export type TaskEvent = {
  sequence: number
  kind: string
  text: string
  occurred_at: string | null
  steps: Array<ExecutionStep>
}

export type ExecutionStep = {
  id: string | null
  title: string
  state: ExecutionStepState
  kind?: ExecutionStepKind
  detail?: string
  exit_code?: number
}

export type ExecutionStepKind =
  | 'command'
  | 'file_change'
  | 'file_read'
  | 'search'
  | 'mcp_tool'
  | 'tool'
  | 'message'

export type ExecutionStepState =
  'running' | 'completed' | 'failed' | 'information'

export type TaskFailureSource = 'cli' | 'service'

export type TaskFailureCategory =
  | 'rate_limit'
  | 'quota_exceeded'
  | 'authentication'
  | 'permission_denied'
  | 'network'
  | 'service_unavailable'
  | 'timeout'
  | 'process'
  | 'protocol'
  | 'interrupted'
  | 'unknown'

export type TaskFailure = {
  source: TaskFailureSource
  category: TaskFailureCategory
  message: string
  http_status: number | null
  code: string | null
}

export type ApprovalKind = 'command' | 'file_change'

export type ApprovalDecision = 'approve_once' | 'deny'

export type ApprovalResponse = {
  request_id: string
  decision: ApprovalDecision
}

export type TaskApproval = {
  request_id: string
  kind: ApprovalKind
  expires_at: string
  detail: string | null
  decision: ApprovalDecision | null
}

export type OutputValidation =
  | { status: 'valid' }
  | { status: 'invalid'; path: string; reason: string }
  | { status: 'missing' }
  | { status: 'truncated' }

export type AnswerSpan = { start: number; end: number }

export type TaskRecord = {
  kind: TaskKind
  summary_origin?: ContextSummaryOrigin
  interactive_approval: boolean
  approvals: Array<TaskApproval>
  id: string
  session_id: string
  parent_task_id: string | null
  handoff?: TaskHandoff
  permission?: PermissionMode
  permission_context?: PermissionContext
  execution_cwd?: string
  cli_id: CliId
  agent_id?: AgentId
  agent_name?: string
  agent_fallback_reason?: AgentFallbackReason
  caller?: string | null
  cwd: string
  worktree_path?: string | null
  worktree_branch?: string | null
  prompt: string
  files?: Array<string> | null
  model: string | null
  reasoning_effort: string | null
  resolved_model?: string
  resolved_reasoning_effort?: string
  state: TaskState
  created_at: string
  updated_at: string
  started_at: string | null
  finished_at: string | null
  last_activity_at: string | null
  queue_position: number | null
  queue_wait_reason?: QueueWaitReason
  provider_session_id: string | null
  output: string
  answer_span?: AnswerSpan
  validation?: OutputValidation
  output_offset?: number | null
  output_total_bytes?: number | null
  output_next_offset?: number | null
  error: string | null
  failure?: TaskFailure
  exit_code: number | null
  output_truncated: boolean
  output_source_truncated?: boolean
  output_storage_shortfall?: boolean
  events: Array<TaskEvent>
  dispatch_created?: boolean
  wait_command?: string | null
}

export type ListSessionsRequest = {
  cwd: string | null
  cli_id: CliId | null
  agent_id?: AgentId
  query: string | null
  cursor: string | null
  limit: number | null
  page?: number
}

export type GetSessionRequest = {
  session_id: string
  cursor: string | null
  limit: number | null
}

export type SessionSummary = {
  id: string
  handoff?: TaskHandoff
  title: string
  cli_id: CliId
  agent_id?: AgentId
  agent_name?: string
  cwd: string
  created_at: string
  updated_at: string
  latest_task_id: string
  state: TaskState
  task_count: number
  has_native_session: boolean
}

export type SessionList = {
  sessions: Array<SessionSummary>
  next_cursor: string | null
  total?: number
}

export type SessionTaskSummary = {
  id: string
  parent_task_id: string | null
  agent_id?: AgentId
  agent_name?: string
  agent_fallback_reason?: AgentFallbackReason
  permission?: PermissionMode
  prompt_preview: string
  output_preview: string
  state: TaskState
  created_at: string
  updated_at: string
}

export type SessionDetail = {
  session: SessionSummary
  tasks: Array<SessionTaskSummary>
  next_cursor: string | null
}

export type TaskIdRequest = { task_id: string }

export type TaskStatusRequest = {
  task_id: string
  after_sequence?: number | null
}

export type TaskResultRequest = {
  task_id: string
  offset?: number | null
  limit?: number | null
}

export type TaskQuery = {
  after_sequence: number | null
  offset: number | null
  limit: number | null
}

export type WaitTaskRequest = { task_id: string; timeout_secs: number | null }

export type ServiceOrigin = 'unknown' | 'cli' | 'desktop'

export type Health = {
  origin: ServiceOrigin
  mcp_command?: string | null
  api_version: number
  version: string
  instance_id: string
  active_tasks: number
  data_dir: string
  started_at: string | null
}

export type UpdateCheckResult = {
  current_version: string
  configured: boolean
  latest_version: string | null
  update_available: boolean
  notes: string | null
  updater_available: boolean
  tag: string | null
  published_at: string | null
  release_url: string | null
  download_url: string | null
  sha256: string | null
  detail: string
}

export type DownloadUpdateRequest = { version: string }

export type InstallUpdateRequest = {
  version: string
  service: StopServiceRequest | null
}

export type UpdateInstallStage =
  | 'checking'
  | 'downloading'
  | 'verifying'
  | 'ready'
  | 'stopping_service'
  | 'installing'
  | 'restarting'

export type UpdateInstallProgress = {
  stage: UpdateInstallStage
  downloaded_bytes: number
  total_bytes: number | null
}

export type TaskActivitySummary = {
  id: string
  kind: TaskKind
  session_id: string
  cli_id: CliId
  agent_id?: AgentId
  agent_name?: string
  caller?: string | null
  is_resume: boolean
  state: TaskState
  queue_wait_reason?: QueueWaitReason
  failure_category?: TaskFailureCategory | null
  stop_unconfirmed: boolean
  updated_at: string
  prompt_preview: string
}

export type ServiceStatus = {
  health: Health
  recent_tasks: Array<TaskActivitySummary>
}

export type ServiceStart =
  | { kind: 'started'; status: ServiceStatus }
  | { kind: 'reused'; status: ServiceStatus }
  | { kind: 'version_mismatch'; status: ServiceStatus }

export type StopServiceRequest = {
  instance_id: string
  active_task_ids: Array<string>
}

export type ServiceStopSnapshot = {
  instance_id: string
  active_tasks: Array<TaskActivitySummary>
}

export type ServiceLogLevel = 'info' | 'warn' | 'error'

export type ServiceLogEntry = {
  id: number
  timestamp: string
  level: ServiceLogLevel
  target: string
  message: string
  detail: string | null
}

export type HistoryUsage = {
  task_count: number
  session_count: number
  database_bytes: number
  log_bytes: number
}

export type PreviewHistoryCleanupRequest = { older_than_days: number }

export type CleanupHistoryRequest = { before: string }

export type HistoryCleanupPreview = {
  before: string
  task_count: number
  session_count: number
  skipped_worktree_sessions: number
  log_count: number
  log_bytes: number
}

export type HistoryCleanupResult = {
  removed_tasks: number
  removed_sessions: number
  skipped_worktree_sessions: number
  removed_logs: number
  freed_log_bytes: number
  failed_logs: number
  log_scan_failed: boolean
  database_compacted: boolean
}

export type ApiError = { code: string; message: string }
