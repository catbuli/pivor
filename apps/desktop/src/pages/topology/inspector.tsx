import { useLayoutEffect, useRef } from 'react'
import {
  ArrowRight,
  ArrowUpRight,
  Bot,
  Network,
  Terminal,
  X,
} from 'lucide-react'
import type { CliId, TaskApproval, TaskRecord } from '@/bindings'
import { CliLogo } from '@/components/cli-logo'
import { translate, useI18n } from '@/i18n'
import { cliMcpState, cliNames, cliState } from '@/lib/cli-labels'
import type { TaskTarget } from '@/lib/dashboard-alerts'
import {
  agentFallbackNotice,
  permissionSource,
  taskIdentityLabel,
  taskPermission,
  taskStateName,
  taskStateTones,
} from '@/lib/task-labels'
import { elapsed, taskTimeline } from '@/lib/task-progress'
import { Button } from '@/ui/components/button'
import { StatusBadge } from '@/ui/components/status-badge'
import {
  callerParticipant,
  matchesSelection,
  orderTasks,
  runRoute,
  taskTitle,
} from './model'
import type {
  Participant,
  TaskLayer,
  TopologyGraph,
  TopologyRoute,
  TopologySelection,
} from './types'

export function participantName(participant?: Participant) {
  if (participant?.otherCount)
    return translate('topology.otherCallers', { count: participant.otherCount })
  return participant?.name ?? translate('topology.unknownCaller')
}

export function ParticipantLogo({ participant }: { participant: Participant }) {
  if (participant.kind === 'preset') return <Bot aria-hidden="true" />
  if (participant.cliId) return <CliLogo cli={participant.cliId} />
  const Icon = participant.kind === 'caller' ? Network : Terminal
  return <Icon aria-hidden="true" />
}

function PresetInspection({ participant }: { participant: Participant }) {
  const { t } = useI18n()
  const { preset, cliId } = participant
  const preferences = preset
    ? [
        [t('round.model'), preset.model ?? t('agents.followCli')],
        [
          t('round.reasoningEffort'),
          preset.reasoning_effort ?? t('agents.followCli'),
        ],
        [
          t('cli.permissions'),
          preset.permission
            ? taskPermission(preset.permission)
            : t('agents.followCli'),
        ],
        [
          t('agents.worktree'),
          t(
            preset.worktree == null
              ? 'agents.followGlobal'
              : preset.worktree
                ? 'agents.worktreeAlways'
                : 'agents.worktreeNever',
          ),
        ],
      ]
    : []
  return (
    <>
      {preset ? (
        <>
          <div>
            <StatusBadge tone={preset.enabled ? 'success' : 'muted'}>
              {t(
                preset.enabled ? 'agents.stateEnabled' : 'agents.stateDisabled',
              )}
            </StatusBadge>
          </div>
          {preset.description && <p>{preset.description}</p>}
        </>
      ) : (
        <p className="topology-inspector-muted">
          {t('topology.presetUnavailable')}
        </p>
      )}
      <dl className="topology-inspector-meta">
        {cliId && (
          <div>
            <dt>{t('agents.boundCli')}</dt>
            <dd className="topology-inspector-cli">
              <CliLogo cli={cliId} />
              {cliNames[cliId]}
            </dd>
          </div>
        )}
        {preferences.map(([label, value]) => (
          <div key={label}>
            <dt>{label}</dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>
    </>
  )
}

export function routeName(graph: TopologyGraph, route: TopologyRoute) {
  return translate('topology.routeName', {
    source: participantName(graph.participants.get(route.sourceId)),
    target: participantName(graph.participants.get(route.targetId)),
  })
}

export function RunRows({
  records,
  layer,
  select,
}: {
  records: TaskRecord[]
  layer: TaskLayer
  select: (selection: TopologySelection) => void
}) {
  const { t } = useI18n()
  if (!records.length)
    return <p className="topology-inspector-muted">{t('topology.noTasks')}</p>
  return (
    <ul className="topology-inspector-runs">
      {records.map((task) => (
        <li key={task.id}>
          <button
            type="button"
            onClick={() => select({ kind: 'task', id: task.id })}
          >
            <CliLogo cli={task.cli_id} />
            <span>
              <strong>{taskTitle(task) || t('topology.untitled')}</strong>
              <small>
                {layer.verifying.has(task.id)
                  ? t('topology.verifying')
                  : taskStateName(task.state)}
              </small>
            </span>
            <ArrowRight size={13} />
          </button>
        </li>
      ))}
    </ul>
  )
}

export function TaskInspection({
  task,
  verifying,
  error,
  approvals,
  now,
  demo,
  onRetry,
  onApproval,
}: {
  task: TaskRecord
  verifying: boolean
  error?: string
  approvals: TaskApproval[]
  now: number
  demo: boolean
  onRetry: () => void
  onApproval: (task: TaskRecord, approval: TaskApproval) => void
}) {
  const { t } = useI18n()
  const { timeline } = taskTimeline(task.events ?? [], task.cli_id)
  const { route } = runRoute(task)
  const caller = participantName(callerParticipant(task.caller))
  const fallbackNotice = agentFallbackNotice(task.agent_fallback_reason)
  const identity = taskIdentityLabel(
    task.cli_id,
    fallbackNotice ? undefined : task.agent_name || task.agent_id,
  )
  const handoff = task.handoff
  const handoffSource =
    handoff &&
    taskIdentityLabel(
      handoff.source_cli_id,
      handoff.source_agent_name || handoff.source_agent_id,
    )
  const relation = t(`topology.${route.relation}`)
  const source =
    route.relation === 'resume'
      ? identity
      : route.relation === 'handoff' && handoffSource
        ? handoffSource
        : caller
  const meta = [
    [t('round.caller'), caller],
    [t('topology.relation'), `${relation} · ${source} → ${identity}`],
    ...(task.parent_task_id
      ? [[t('topology.parentTask'), task.parent_task_id]]
      : []),
    ...(handoff
      ? [
          [
            t('topology.handoffSource'),
            `${handoffSource} · ${handoff.source_task_id}`,
          ],
        ]
      : []),
    [
      t('round.model'),
      task.resolved_model || task.model || t('round.notRecorded'),
    ],
    [
      t('round.reasoningEffort'),
      task.resolved_reasoning_effort ||
        task.reasoning_effort ||
        t('round.notRecorded'),
    ],
    [
      t('round.permissionSource'),
      `${taskPermission(task.permission)} · ${permissionSource(task)}`,
    ],
    [t('topology.workspace'), task.cwd],
    ...(task.worktree_path
      ? [[t('round.worktreePath'), task.worktree_path]]
      : []),
    ...(task.worktree_branch
      ? [[t('round.worktreeBranch'), task.worktree_branch]]
      : []),
  ]
  return (
    <>
      <div className="topology-inspector-status">
        <StatusBadge tone={verifying ? 'muted' : taskStateTones[task.state]}>
          {verifying ? t('topology.verifying') : taskStateName(task.state)}
        </StatusBadge>
        <span>{!verifying && elapsed(task, now).description}</span>
      </div>
      {fallbackNotice && <p className="text-warning">{fallbackNotice}</p>}
      {approvals.map((approval) => (
        <section className="topology-approval" key={approval.request_id}>
          <h3>{t(`approval.${approval.kind}`)}</h3>
          <p>{approval.detail}</p>
          <small>
            {t('approval.expiry', {
              time: new Date(approval.expires_at).toLocaleTimeString(),
            })}
          </small>
          <Button
            preset="secondary"
            size="xs"
            onClick={() => onApproval(task, approval)}
          >
            {t(demo ? 'topology.simulateApproval' : 'topology.openApproval')}
            {!demo && <ArrowUpRight />}
          </Button>
        </section>
      ))}
      {(task.failure?.message || task.error) && (
        <p className="topology-inspector-error">
          {task.failure?.message || task.error}
        </p>
      )}
      <details className="topology-instruction">
        <summary>{t('topology.instruction')}</summary>
        <p>{task.prompt}</p>
      </details>
      <dl className="topology-inspector-meta">
        {meta.map(([label, value]) => (
          <div key={label}>
            <dt>{label}</dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>
      <section className="topology-run-steps">
        <h3>{t('progress.title')}</h3>
        {error && (
          <div className="topology-detail-error" role="status">
            <p>{t('topology.detailError', { error })}</p>
            <Button preset="secondary" size="xs" onClick={onRetry}>
              {t('common.retry')}
            </Button>
          </div>
        )}
        {timeline.length ? (
          <ol>
            {timeline.slice(-6).map((step) => (
              <li
                key={step.key}
                data-state={step.state}
                title={step.detail ?? step.title}
              >
                <span className="topology-dot" />
                <span>{step.title}</span>
              </li>
            ))}
          </ol>
        ) : (
          !error && (
            <p className="topology-inspector-muted">{t('progress.empty')}</p>
          )
        )}
      </section>
    </>
  )
}

export function TopologyInspector({
  graph,
  layer,
  selection,
  task,
  detailError,
  approvals,
  now,
  demo,
  select,
  onOpenTask,
  onSelectCli,
  onOpenAgents,
  onApproval,
  onRetry,
}: {
  graph: TopologyGraph
  layer: TaskLayer
  selection: NonNullable<TopologySelection>
  task?: TaskRecord
  detailError?: string
  approvals: ReadonlyMap<string, TaskApproval[]>
  now: number
  demo: boolean
  select: (selection: TopologySelection) => void
  onOpenTask: (task: TaskTarget) => void
  onSelectCli: (id: CliId) => void
  onOpenAgents: () => void
  onApproval: (task: TaskRecord, approval: TaskApproval) => void
  onRetry: () => void
}) {
  const { t } = useI18n()
  const panel = useRef<HTMLElement>(null)

  useLayoutEffect(() => {
    const element = panel.current
    if (!element) return
    const previous = document.activeElement
    element.focus({ preventScroll: true })
    return () => {
      if (
        element.contains(document.activeElement) &&
        previous instanceof HTMLElement &&
        previous.isConnected
      )
        previous.focus({ preventScroll: true })
    }
  }, [])

  const participant =
    selection.kind === 'participant'
      ? graph.participants.get(selection.id)
      : undefined
  const route =
    selection.kind === 'route' ? graph.routes.get(selection.id) : undefined
  const records = orderTasks(
    layer.records.filter(
      ({ id }) =>
        matchesSelection(graph, id, selection) &&
        (selection.kind !== 'filter' || !layer.verifying.has(id)),
    ),
    new Set(approvals.keys()),
  )
  const isPreset = participant?.kind === 'preset'
  const settings = demo || isPreset ? undefined : participant?.cliId
  const execution = cliState(
    participant?.execution?.config,
    participant?.execution?.status,
  )
  const mcp = cliMcpState(participant?.mcp)
  const title = participant
    ? participantName(participant)
    : task
      ? taskTitle(task) || t('topology.untitled')
      : route
        ? routeName(graph, route)
        : selection.kind === 'filter'
          ? t(`topology.filter.${selection.id}`)
          : t('topology.inspector')

  return (
    <aside
      ref={panel}
      tabIndex={-1}
      className="topology-inspector"
      aria-label={title}
    >
      <header className="topology-inspector-heading">
        {participant && <ParticipantLogo participant={participant} />}
        {task && <CliLogo cli={task.cli_id} />}
        <div>
          <h2 title={title}>{title}</h2>
          {participant && <p>{t(`topology.${participant.kind}`)}</p>}
          {route && <p>{t(`topology.${route.relation}`)}</p>}
        </div>
        <Button
          size="icon-xs"
          preset="ghost"
          aria-label={t('common.close')}
          title={t('common.close')}
          onClick={() => select(null)}
        >
          <X />
        </Button>
      </header>
      <div className="topology-inspector-content">
        {isPreset && <PresetInspection participant={participant} />}
        {participant && !isPreset && !demo && (
          <dl className="topology-inspector-meta">
            <div>
              <dt>{t('topology.execution')}</dt>
              <dd>
                <StatusBadge tone={execution.tone}>
                  {execution.label}
                </StatusBadge>
              </dd>
            </div>
            <div>
              <dt>{t('mcp.title')}</dt>
              <dd>
                <StatusBadge tone={mcp.tone}>{mcp.label}</StatusBadge>
              </dd>
            </div>
          </dl>
        )}
        {task ? (
          <TaskInspection
            task={task}
            verifying={layer.verifying.has(task.id)}
            error={detailError}
            approvals={approvals.get(task.id) ?? []}
            now={now}
            demo={demo}
            onRetry={onRetry}
            onApproval={onApproval}
          />
        ) : (
          <RunRows records={records} layer={layer} select={select} />
        )}
      </div>
      {(isPreset || settings || (task && !demo)) && (
        <footer className="topology-inspector-actions">
          {isPreset && (
            <Button preset="secondary" size="sm" onClick={onOpenAgents}>
              {t('topology.openAgents')}
              <ArrowUpRight />
            </Button>
          )}
          {settings && (
            <Button
              preset="secondary"
              size="sm"
              onClick={() => onSelectCli(settings)}
            >
              {t('topology.openCliSettings')}
              <ArrowUpRight />
            </Button>
          )}
          {task && !demo && (
            <Button
              preset="secondary"
              size="sm"
              onClick={() =>
                onOpenTask({ id: task.id, session_id: task.session_id })
              }
            >
              {t('topology.openTask')}
              <ArrowUpRight />
            </Button>
          )}
        </footer>
      )}
    </aside>
  )
}
