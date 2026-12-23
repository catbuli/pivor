import { getLocale, translate, type MessageKey } from '@/i18n/locale'
import type {
  AgentFallbackReason,
  CliId,
  ContextSummaryReason,
  ContextSummaryStatus,
  PermissionMode,
  PermissionSource,
  TaskApproval,
  TaskHandoff,
  TaskRecord,
  TaskState,
} from '@/bindings'
import { cliNames } from '@/lib/cli-labels'

const taskStateLabels: Record<TaskState, MessageKey> = {
  queued: 'taskState.queued',
  starting: 'taskState.starting',
  running: 'taskState.running',
  waiting_input: 'taskState.waiting_input',
  cancelling: 'taskState.cancelling',
  succeeded: 'taskState.succeeded',
  failed: 'taskState.failed',
  cancelled: 'taskState.cancelled',
  interrupted: 'taskState.interrupted',
}

const agentFallbackLabels: Record<AgentFallbackReason, MessageKey> = {
  disabled: 'round.agentFallbackDisabled',
  deleted: 'round.agentFallbackDeleted',
  cli_changed: 'round.agentFallbackCliChanged',
}

export function agentFallbackNotice(reason?: AgentFallbackReason) {
  return reason ? translate(agentFallbackLabels[reason]) : null
}

export function taskIdentityLabel(cliId: CliId, agentName?: string | null) {
  const name = agentName?.trim()
  return name ? `${name} · ${cliNames[cliId]}` : cliNames[cliId]
}

export function taskStateName(state: TaskState) {
  return translate(taskStateLabels[state])
}

export function taskProgressLabel(
  task: Pick<TaskRecord, 'state' | 'queue_wait_reason' | 'handoff'>,
) {
  return task.state === 'queued' &&
    (task.queue_wait_reason === 'context_summary' ||
      task.handoff?.summary_status === 'pending')
    ? translate('contextSummary.pending')
    : taskStateName(task.state)
}

const summaryStatuses: Record<ContextSummaryStatus, MessageKey> = {
  pending: 'contextSummary.pending',
  summarized: 'contextSummary.summarized',
  fallback: 'contextSummary.original',
  skipped: 'contextSummary.original',
  aborted: 'contextSummary.aborted',
}

export function summaryStatusLabel(
  status: ContextSummaryStatus,
  reason?: ContextSummaryReason,
) {
  const label = translate(summaryStatuses[status])
  return reason
    ? `${label} · ${translate(`contextSummary.reason.${reason}`)}`
    : label
}

export function taskPermission(permission?: PermissionMode) {
  if (!permission) return translate('round.notRecorded')
  return translate(
    permission === 'read_only' ? 'cli.readOnly' : 'cli.allowEdits',
  )
}

const permissionSources: Record<PermissionSource, MessageKey> = {
  request: 'round.permissionRequest',
  agent: 'round.permissionAgent',
  settings: 'round.permissionSettings',
  handoff_default: 'round.permissionHandoff',
  resume_fallback: 'round.permissionResumeFallback',
}

export function permissionSource(task: TaskRecord) {
  const source = task.permission_context?.source
  return translate(source ? permissionSources[source] : 'round.notRecorded')
}

export function permissionChange(task: TaskRecord) {
  if (
    task.permission !== 'allow_edits' ||
    task.permission_context?.previous_permission !== 'read_only'
  )
    return null
  const workspace = task.handoff?.worktree_owner_session_id
    ? 'handoff.shared'
    : task.worktree_path
      ? 'round.managedWorkspace'
      : 'round.originalWorkspace'
  return translate('round.permissionChange', {
    source: permissionSource(task),
    workspace: translate(workspace),
  })
}

export function approvalSandbox(
  task: Pick<TaskRecord, 'permission' | 'permission_context'>,
) {
  if (task.permission_context?.native_mode !== 'read-only + ask') return null
  const policy = translate(
    task.permission === 'allow_edits'
      ? 'round.approvalPerOperation'
      : 'round.approvalAutoDenied',
  )
  return {
    notice: translate('round.approvalSandbox', { policy }),
    grant: translate('approval.sandboxGrant'),
    rows: [
      {
        label: translate('round.nativeSandbox'),
        value: translate('round.sandboxReadOnly'),
      },
      {
        label: translate('round.approvalPolicy'),
        value: policy,
      },
    ],
  }
}

export function taskPolicyRows(
  task: Pick<
    TaskRecord,
    'cli_id' | 'permission' | 'permission_context' | 'interactive_approval'
  >,
) {
  const context = task.permission_context
  const rows: { label: string; value: string }[] = []
  if (
    task.cli_id === 'zcode' &&
    task.permission === 'allow_edits' &&
    task.interactive_approval
  ) {
    rows.push({
      label: translate('round.approvalPolicy'),
      value: translate('round.zcodeApprovalPolicy'),
    })
  }
  if (context?.auto_review) {
    rows.push({
      label: translate('cli.autoReview'),
      value: translate('round.autoReviewRequested'),
    })
    if (task.cli_id === 'deepseek') {
      rows.push({
        label: translate('round.autoReviewGrant'),
        value: translate('round.deepseekAutoReviewAccess'),
      })
    }
  }

  if (context?.antigravity_sandbox) {
    rows.push(
      {
        label: translate('round.allowedDomainCount'),
        value: String(context.antigravity_sandbox.allowed_domain_count),
      },
      {
        label: translate('round.writableRoots'),
        value: String(context.antigravity_sandbox.writable_root_count),
      },
    )
  } else if (context?.codex_sandbox) {
    rows.push(
      {
        label: translate('round.networkAccess'),
        value: translate(
          context.codex_sandbox.network_access
            ? 'round.networkOn'
            : 'round.networkOff',
        ),
      },
      {
        label: translate('round.writableRoots'),
        value: String(context.codex_sandbox.writable_root_count),
      },
    )
  } else if (context?.deepseek_sandbox) {
    rows.push({
      label: translate('round.writableRoots'),
      value: String(context.deepseek_sandbox.writable_root_count),
    })
  }
  return rows
}

export function approvalStatus(
  task: Pick<TaskRecord, 'state'>,
  approval: TaskApproval,
  sent: boolean,
) {
  if (
    task.state === 'waiting_input' &&
    !!approval.detail &&
    !approval.decision &&
    !sent
  )
    return 'pending'
  return approval.decision ?? (sent ? 'sent' : 'closed')
}

export function handoffContext(handoff: TaskHandoff) {
  const items = [
    (handoff.include_prompt ||
      handoff.include_output ||
      handoff.include_steps) &&
      translate('handoff.state'),
    handoff.include_prompt && translate('handoff.prompt'),
    handoff.include_output && translate('handoff.output'),
    handoff.include_changes && translate('handoff.changes'),
    handoff.include_steps && translate('handoff.steps'),
    handoff.include_diff_stats && translate('handoff.diffStats'),
    handoff.history_scope === 'session' && translate('handoff.sessionScope'),
    handoff.history_scope === 'chain' && translate('handoff.chainScope'),
  ].filter((item): item is string => !!item)
  if (!items.length) return translate('handoff.noContext')
  const locale = getLocale()
  return translate('handoff.context', {
    items:
      locale === 'zh-CN'
        ? items.join('、')
        : new Intl.ListFormat(locale).format(items),
  })
}

export function handoffWorkspace(handoff: TaskHandoff) {
  if (handoff.worktree_owner_session_id) return translate('handoff.shared')
  return translate(
    handoff.workspace === 'original' ? 'handoff.original' : 'handoff.source',
  )
}

export function worktreeDetail(message: string) {
  if (message === 'Wait for all tasks using this worktree to finish')
    return translate('worktree.waitForShared')
  if (message === 'Only the original session can clean up this shared worktree')
    return translate('worktree.ownerOnly')
  return message
}

export const isTaskActive = (state: TaskState) =>
  ['queued', 'starting', 'running', 'waiting_input', 'cancelling'].includes(
    state,
  )

export function taskTime(value: string) {
  return new Date(value).toLocaleString(getLocale(), {
    year: 'numeric',
    month: 'numeric',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  })
}

export const taskStateTones = {
  queued: 'warning',
  starting: 'info',
  running: 'info',
  waiting_input: 'warning',
  cancelling: 'warning',
  succeeded: 'success',
  failed: 'danger',
  cancelled: 'muted',
  interrupted: 'danger',
} as const

function pathParts(path: string) {
  return path.split(/[/\\]+/).filter(Boolean)
}

export function pathName(path: string) {
  return pathParts(path).at(-1) ?? path
}

export function shortPath(path: string, levels = 2) {
  const parts = pathParts(path)
  return parts.length > levels ? `…/${parts.slice(-levels).join('/')}` : path
}

export function relativeTaskTime(value: string, now: number) {
  const minutes = Math.max(0, Math.floor((now - Date.parse(value)) / 60000))
  if (minutes < 1) return translate('time.justNow')
  const relative = new Intl.RelativeTimeFormat(getLocale(), { style: 'short' })
  if (minutes < 60) return relative.format(-minutes, 'minute')
  const hours = Math.floor(minutes / 60)
  if (hours < 24) return relative.format(-hours, 'hour')
  const days = Math.floor(hours / 24)
  if (days < 7) return relative.format(-days, 'day')
  return new Date(value).toLocaleDateString(getLocale())
}

export function nextRelativeTaskTime(value: string, now: number) {
  const start = Date.parse(value)
  const minutes = Math.max(0, Math.floor((now - start) / 60_000))
  if (minutes < 60) return start + (minutes + 1) * 60_000
  if (minutes < 1440) return start + (Math.floor(minutes / 60) + 1) * 3_600_000
  if (minutes < 10_080)
    return start + (Math.floor(minutes / 1440) + 1) * 86_400_000
  return Infinity
}

export function sortActiveTasks(tasks: TaskRecord[]) {
  return tasks
    .filter((task) => isTaskActive(task.state))
    .sort((left, right) => {
      if (left.state === 'queued' && right.state === 'queued') {
        return (
          (left.queue_position ?? Infinity) -
            (right.queue_position ?? Infinity) ||
          left.created_at.localeCompare(right.created_at)
        )
      }
      if (left.state === 'queued') return 1
      if (right.state === 'queued') return -1
      return left.created_at.localeCompare(right.created_at)
    })
}
