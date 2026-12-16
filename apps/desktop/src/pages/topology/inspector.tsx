import { useLayoutEffect, useRef, type ReactNode } from 'react'
import { ArrowRight, ArrowUpRight, Network, Terminal, X } from 'lucide-react'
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
import { PresetIcon } from './preset-icon'
import type { useTopologyTurn } from './use-topology'
import type {
  Participant,
  TaskLayer,
  TopologyGraph,
  TopologyRoute,
  TopologySelection,
} from './types'

export function participantName(participant?: Participant) {
  if (participant?.kind === 'system')
    return translate('contextSummary.node', {
      cli: participant.cliId ? cliNames[participant.cliId] : '',
    })
  if (participant?.otherCount)
    return translate('topology.otherCallers', { count: participant.otherCount })
  return participant?.name ?? translate('topology.unknownCaller')
}

export function ParticipantLogo({ participant }: { participant: Participant }) {
  if (participant.kind === 'system') return <PresetIcon />
  if (participant.kind === 'preset') return <PresetIcon />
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
  hover,
}: {
  records: TaskRecord[]
  layer: TaskLayer
  select: (selection: TopologySelection) => void
  hover: (selection: TopologySelection) => void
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
            onPointerEnter={() => hover({ kind: 'task', id: task.id })}
            onPointerLeave={() => hover(null)}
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

export function runEndpoints(task: TaskRecord, graph: TopologyGraph) {
  const route =
    graph.routes.get(graph.runs.get(task.id)?.routeId ?? '') ??
    runRoute(task).route
  const handoff = task.handoff
  const origin = graph.participants.get(route.sourceId)
  const handoffSource =
    handoff &&
    taskIdentityLabel(
      handoff.source_cli_id,
      handoff.source_agent_name || handoff.source_agent_id,
    )
  const source = route.sourceId.startsWith('caller:')
    ? participantName(origin ?? callerParticipant(task.caller))
    : origin?.kind === 'system'
      ? participantName(origin)
      : origin?.cliId
      ? taskIdentityLabel(
          origin.cliId,
          origin.kind === 'preset' ? origin.name : undefined,
        )
      : (handoffSource ?? participantName(origin))
  const participant = graph.participants.get(route.targetId)
  const agentName = route.targetId.startsWith('preset:')
    ? participant?.name || task.agent_name || task.agent_id
    : undefined
  return {
    route,
    source,
    target: participant?.kind === 'system' ? participantName(participant) : taskIdentityLabel(task.cli_id, agentName),
    handoffSource,
  }
}

type SessionTurn = Partial<ReturnType<typeof useTopologyTurn>>

export function TaskInspection({
  graph,
  sessionTurn,
  onPreviousRound,
  task,
  verifying,
  error,
  approvals,
  now,
  demo,
  onRetry,
  onApproval,
}: {
  graph: TopologyGraph
  sessionTurn: SessionTurn
  onPreviousRound: (task: TaskRecord) => void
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
  const { route, source, target, handoffSource } = runEndpoints(task, graph)
  const fallbackNotice = agentFallbackNotice(task.agent_fallback_reason)
  const meta: [string, ReactNode][] = [
    [t('topology.relation'), t(`topology.${route.relation}`)],
    [t('topology.callSource'), source],
    [t('topology.actualExecution'), target],
    [
      t('topology.sessionMode'),
      t(
        route.relation === 'resume'
          ? 'topology.reuseSession'
          : 'topology.newSession',
      ),
    ],
    [
      t('topology.sessionTurn'),
      sessionTurn.turn === undefined
        ? t(sessionTurn.loading ? 'common.loading' : 'round.notRecorded')
        : t('topology.turnNumber', { count: sessionTurn.turn }),
    ],
    ...(task.parent_task_id
      ? [
          [
            t('topology.parentTask'),
            <button
              type="button"
              className="topology-previous-round"
              onClick={() => onPreviousRound(task)}
            >
              <span>{task.parent_task_id}</span>
              <ArrowUpRight size={12} aria-hidden="true" />
            </button>,
          ] as [string, ReactNode],
        ]
      : []),
    [t('topology.pivorSession'), task.session_id],
    [
      t('topology.nativeSession'),
      task.provider_session_id || t('round.notRecorded'),
    ],
    ...(handoffSource && task.handoff
      ? [
          [
            t(
              route.relation === 'resume'
                ? 'topology.historicalHandoff'
                : 'topology.handoffSource',
            ),
            `${handoffSource} · ${task.handoff.source_task_id}`,
          ] as [string, ReactNode],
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
      ? [[t('round.worktreePath'), task.worktree_path] as [string, ReactNode]]
      : []),
    ...(task.worktree_branch
      ? [
          [t('round.worktreeBranch'), task.worktree_branch] as [
            string,
            ReactNode,
          ],
        ]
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
      {sessionTurn.error && (
        <div className="topology-detail-error" role="status">
          <p>{t('topology.sessionError', { error: sessionTurn.error })}</p>
          <Button preset="secondary" size="xs" onClick={sessionTurn.retry}>
            {t('common.retry')}
          </Button>
        </div>
      )}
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
  sessionTurn,
  onPreviousRound,
  approvals,
  now,
  demo,
  select,
  hover,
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
  sessionTurn: SessionTurn
  onPreviousRound: (task: TaskRecord) => void
  approvals: ReadonlyMap<string, TaskApproval[]>
  now: number
  demo: boolean
  select: (selection: TopologySelection) => void
  hover: (selection: TopologySelection) => void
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
  const isSystem = participant?.kind === 'system'
  const settings = demo || isPreset || isSystem ? undefined : participant?.cliId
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
          {route && (
            <p>{t(route.summaryFlow === 'bypassed' ? 'topology.summaryBypassed' : `topology.${route.relation}`)}</p>
          )}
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
        {participant && !isPreset && !isSystem && !demo && (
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
            graph={graph}
            sessionTurn={sessionTurn}
            onPreviousRound={onPreviousRound}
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
          <RunRows records={records} layer={layer} select={select} hover={hover} />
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
                onOpenTask({ id: task.id, session_id: task.session_id, kind: task.kind })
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
