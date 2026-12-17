import { translate, type Locale } from '@/i18n/locale'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import type {
  ApprovalResponse,
  CliStatus,
  Health,
  Settings,
  TaskQuery,
  TaskKind,
  TaskRecord,
  TaskDiffSummary,
  TaskStreamEvent,
  McpClientStatus,
  InstallMcpRequest,
  InstallMcpResult,
  DiagnoseMcpRequest,
  ListSessionsRequest,
  GetSessionRequest,
  SessionList,
  SessionDetail,
  SessionWorktreeStatus,
  CleanupWorktreeRequest,
  DiscoverExecutablesRequest,
  DiscoverCliModelsRequest,
  CliAccountRequest,
  CliLoginRequest,
  CliLoginResult,
  CliModelCatalog,
  ExecutableCandidates,
  ServiceStart,
  ServiceStatus,
  ServiceStopSnapshot,
  StopServiceRequest,
  HistoryUsage,
  HistoryCleanupPreview,
  HistoryCleanupResult,
  PreviewHistoryCleanupRequest,
  CleanupHistoryRequest,
  ServiceLogEntry,
  UpdateCheckResult,
  DownloadUpdateRequest,
  InstallUpdateRequest,
  UpdateInstallProgress,
} from './bindings'
import { externalHttpsUrl } from '@/lib/external-url'

type DesktopNavigation = {
  page: 'dashboard' | 'clis' | 'activity' | 'service'
  task_id: string | null
  session_id: string | null
}

export type Snapshot = {
  health: Health
  settings: Settings
  clis: CliStatus[]
  cli_path: string
}

function previewToken() {
  return (
    document.querySelector<HTMLMetaElement>('meta[name="pivor-preview-token"]')
      ?.content ?? ''
  )
}

async function preview<T>(
  path: string,
  method = 'GET',
  body?: unknown,
): Promise<T> {
  const response = await fetch(`/__pivor${path}`, {
    method,
    headers: {
      'Content-Type': 'application/json',
      'X-Pivor-Preview-Token': previewToken(),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  const value = await response.json()
  if (!response.ok)
    throw Object.assign(
      new Error(value.message ?? translate('api.requestFailed')),
      { code: value.code },
    )
  return value as T
}

export const api = {
  native: isTauri(),
  setDesktopLocale: async (locale: Locale) => {
    if (isTauri()) await invoke<void>('set_desktop_locale', { locale })
  },
  desktopVersion: async (): Promise<string> =>
    isTauri()
      ? invoke<string>('desktop_version')
      : import.meta.env.PIVOR_DESKTOP_VERSION,
  checkForUpdates: async (): Promise<UpdateCheckResult> =>
    isTauri()
      ? invoke<UpdateCheckResult>('check_for_updates')
      : {
          current_version: import.meta.env.PIVOR_DESKTOP_VERSION,
          configured: false,
          latest_version: null,
          update_available: false,
          notes: null,
          updater_available: false,
          tag: null,
          published_at: null,
          release_url: null,
          download_url: null,
          sha256: null,
          get detail() {
            return translate('updates.previewOnly')
          },
        },
  localChangelog: async (): Promise<string> =>
    isTauri()
      ? invoke<string>('local_changelog')
      : (await import('../../../CHANGELOG.md?raw')).default,
  downloadUpdate: async (
    request: DownloadUpdateRequest,
    onProgress: (progress: UpdateInstallProgress) => void,
  ) => {
    await runUpdateCommand('download_update', request, onProgress)
  },
  updateStopSnapshot: () =>
    invoke<ServiceStopSnapshot | null>('get_update_stop_snapshot'),
  installUpdate: (
    request: InstallUpdateRequest,
    onProgress: (progress: UpdateInstallProgress) => void,
    beforeInvoke?: () => boolean,
  ) => runUpdateCommand('install_update', request, onProgress, beforeInvoke),
  openExternalUrl: async (url: string) => {
    if (isTauri()) return invoke<void>('open_external_url', { url })
    const href = externalHttpsUrl(url)
    if (!href) throw new Error(translate('api.invalidHttps'))
    window.open(href, '_blank', 'noopener,noreferrer')
  },
  historyUsage: () =>
    isTauri()
      ? invoke<HistoryUsage>('history_usage')
      : preview<HistoryUsage>('/history'),
  previewHistoryCleanup: (request: PreviewHistoryCleanupRequest) =>
    isTauri()
      ? invoke<HistoryCleanupPreview>('preview_history_cleanup', { request })
      : preview<HistoryCleanupPreview>('/history/preview', 'POST', request),
  cleanupHistory: (request: CleanupHistoryRequest) =>
    isTauri()
      ? invoke<HistoryCleanupResult>('cleanup_history', { request })
      : preview<HistoryCleanupResult>('/history/cleanup', 'POST', request),
  serviceStatus: () =>
    isTauri()
      ? invoke<ServiceStatus>('get_service_status')
      : preview<ServiceStatus>('/service'),
  takeServiceStartup: () => invoke<ServiceStart | null>('take_service_startup'),
  controlService: (
    action: 'start' | 'stop' | 'restart' | 'switch',
    request?: StopServiceRequest,
  ) =>
    invoke<ServiceStart | null>('control_service', {
      action,
      request: request ?? null,
    }),
  openDataDirectory: () => invoke<void>('open_data_directory'),
  openServiceLog: () => invoke<void>('open_service_log'),
  testNotification: () => invoke<void>('test_notification'),
  takeNavigation: () =>
    invoke<DesktopNavigation | null>('take_desktop_navigation'),
  discoverExecutables: (request: DiscoverExecutablesRequest) =>
    isTauri()
      ? invoke<ExecutableCandidates>('discover_executables', { request })
      : preview<ExecutableCandidates>('/clis/executables', 'POST', request),
  cliModels: (request: DiscoverCliModelsRequest) =>
    isTauri()
      ? invoke<CliModelCatalog>('discover_cli_models', { request })
      : preview<CliModelCatalog>('/clis/models', 'POST', request),
  cliLogin: (request: CliLoginRequest) =>
    invoke<CliLoginResult>('cli_login', { request }),
  cliAccount: (request: CliAccountRequest) =>
    invoke<string | null>('cli_account', { request }),
  cliLogout: (request: CliAccountRequest) =>
    invoke<void>('cli_logout', { request }),
  connections: (refresh = true) =>
    isTauri()
      ? invoke<McpClientStatus[]>('scan_mcp_clients', { refresh })
      : preview<McpClientStatus[]>(
          refresh ? '/connections' : '/connections?refresh=false',
        ),
  installMcp: (request: InstallMcpRequest) =>
    isTauri()
      ? invoke<InstallMcpResult>('install_mcp', { request })
      : preview<InstallMcpResult>('/connections/install', 'POST', request),
  checkMcp: (request: DiagnoseMcpRequest) =>
    isTauri()
      ? invoke<McpClientStatus>('check_mcp', { request })
      : preview<McpClientStatus>('/connections/check', 'POST', request),
  snapshot: () =>
    isTauri() ? invoke<Snapshot>('snapshot') : preview<Snapshot>('/snapshot'),
  tasks: (kind?: TaskKind) =>
    isTauri()
      ? invoke<TaskRecord[]>('get_tasks', { kind })
      : preview<TaskRecord[]>(
          kind ? `/tasks${queryString({ kind })}` : '/tasks?active=true',
        ),
  sessions: (request: ListSessionsRequest, kind: TaskKind = 'standard') =>
    isTauri()
      ? invoke<SessionList>('list_sessions', { request, kind })
      : preview<SessionList>(`/sessions${queryString({ ...request, kind })}`),
  session: (request: GetSessionRequest, kind: TaskKind = 'standard') =>
    isTauri()
      ? invoke<SessionDetail>('get_session', { request, kind })
      : preview<SessionDetail>(
          `/sessions/${encodeURIComponent(request.session_id)}${queryString({
            cursor: request.cursor,
            limit: request.limit,
            kind,
          })}`,
        ),
  task: (id: string) =>
    isTauri()
      ? invoke<TaskRecord>('get_task', { id })
      : preview<TaskRecord>(`/tasks/${encodeURIComponent(id)}`),
  taskDiff: (id: string) =>
    isTauri()
      ? invoke<TaskDiffSummary>('task_diff', { id })
      : preview<TaskDiffSummary>(`/tasks/${encodeURIComponent(id)}/diff`),
  sessionWorktree: (id: string) =>
    isTauri()
      ? invoke<SessionWorktreeStatus>('session_worktree', { id })
      : preview<SessionWorktreeStatus>(
          `/sessions/${encodeURIComponent(id)}/worktree`,
        ),
  cleanupSessionWorktree: (id: string, request: CleanupWorktreeRequest) =>
    isTauri()
      ? invoke<void>('cleanup_session_worktree', { id, request })
      : preview<void>(
          `/sessions/${encodeURIComponent(id)}/worktree/cleanup`,
          'POST',
          request,
        ),
  taskView: (id: string, query: Partial<TaskQuery>) =>
    isTauri()
      ? invoke<TaskRecord>('get_task', { id, query })
      : preview<TaskRecord>(
          `/tasks/${encodeURIComponent(id)}${queryString(query)}`,
        ),
  save: (settings: Settings) =>
    isTauri()
      ? invoke<Settings>('save_settings', { settings })
      : preview<Settings>('/settings', 'PUT', settings),
  answerApproval: (id: string, response: ApprovalResponse) =>
    isTauri()
      ? invoke<void>('answer_approval', { id, response })
      : preview<void>(
          `/tasks/${encodeURIComponent(id)}/approval`,
          'POST',
          response,
        ),
  cancel: (id: string) =>
    isTauri()
      ? invoke<TaskRecord>('cancel_task', { id })
      : preview<TaskRecord>(`/tasks/${id}/cancel`, 'POST'),
}

export function subscribeTaskStream(
  onEvent: (event: TaskStreamEvent) => void,
  onConnection: (connected: boolean) => void,
) {
  return subscribeStream(
    '/api/v1/tasks/stream',
    'pivor://task-event',
    onEvent,
    {
      eventName: 'pivor://task-stream-status',
      command: 'task_stream_connected',
      onChange: onConnection,
    },
  )
}

export function subscribeServiceLogStream(
  onEntry: (entry: ServiceLogEntry) => void,
) {
  return subscribeStream('/api/v1/logs/stream', 'service-log', onEntry)
}

function subscribeStream<T>(
  path: string,
  eventName: string,
  onEvent: (event: T) => void,
  connection?: {
    eventName: string
    command: string
    onChange: (connected: boolean) => void
  },
) {
  if (isTauri()) {
    let active = true
    let statusReceived = false
    const listeners = [
      listen<T>(eventName, ({ payload }) => {
        if (active) onEvent(payload)
      }),
    ]
    if (connection) {
      listeners.push(
        listen<boolean>(connection.eventName, ({ payload }) => {
          statusReceived = true
          if (active) connection.onChange(payload)
        }),
      )
    }
    void Promise.all(listeners)
      .then(() => active && connection && invoke<boolean>(connection.command))
      .then((connected) => {
        if (active && !statusReceived && typeof connected === 'boolean')
          connection?.onChange(connected)
      })
      .catch(() => {
        if (active) connection?.onChange(false)
      })
    return () => {
      active = false
      for (const listener of listeners)
        void listener.then((dispose) => dispose()).catch(() => {})
    }
  }

  let source: EventSource
  let retry: ReturnType<typeof setTimeout>
  let watchdog: ReturnType<typeof setTimeout>
  function resetWatchdog() {
    clearTimeout(watchdog)
    watchdog = setTimeout(reconnect, 35_000)
  }
  function reconnect() {
    source.close()
    clearTimeout(watchdog)
    clearTimeout(retry)
    connection?.onChange(false)
    retry = setTimeout(connect, 1500)
  }
  function connect() {
    const query = new URLSearchParams({ preview_token: previewToken() })
    source = new EventSource(`${path}?${query}`)
    resetWatchdog()
    source.onopen = () => {
      resetWatchdog()
      connection?.onChange(true)
    }
    source.onmessage = (message) => {
      resetWatchdog()
      try {
        onEvent(JSON.parse(message.data) as T)
      } catch {
        reconnect()
      }
    }
    source.addEventListener('heartbeat', resetWatchdog)
    source.onerror = reconnect
  }
  connect()
  return () => {
    source.close()
    clearTimeout(watchdog)
    clearTimeout(retry)
  }
}

async function runUpdateCommand(
  command: 'download_update' | 'install_update',
  request: DownloadUpdateRequest | InstallUpdateRequest,
  onProgress: (progress: UpdateInstallProgress) => void,
  beforeInvoke?: () => boolean,
) {
  if (!isTauri()) throw new Error(translate('updates.installNativeOnly'))
  const dispose = await listen<UpdateInstallProgress>(
    'pivor://update-progress',
    ({ payload }) => onProgress(payload),
  )
  try {
    if (beforeInvoke?.() === false) return false
    await invoke<void>(command, { request })
    return true
  } finally {
    dispose()
  }
}

function queryString(
  values: Record<string, string | number | null | undefined>,
) {
  const query = new URLSearchParams()
  for (const [key, value] of Object.entries(values)) {
    if (value != null) query.set(key, String(value))
  }
  return `?${query}`
}
export function errorMessage(error: unknown) {
  if (typeof error === 'object' && error && 'code' in error) {
    if (error.code === 'service_version_mismatch')
      return translate('service.switchRequired')
    if (
      error.code === 'instance_mismatch' ||
      error.code === 'service_tasks_changed'
    )
      return translate('service.reviewAgain')
  }
  if (error instanceof Error) return error.message
  if (typeof error === 'object' && error && 'message' in error)
    return String(error.message)
  return String(error)
}
