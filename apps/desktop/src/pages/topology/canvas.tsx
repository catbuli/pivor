import { useLayoutEffect, useRef, useState, type RefObject } from 'react'
import { ArrowUpRight, X } from 'lucide-react'
import type { TaskApproval, TaskRecord } from '@/bindings'
import { useI18n } from '@/i18n'
import { agentFallbackNotice, taskStateName } from '@/lib/task-labels'
import { taskTimeline } from '@/lib/task-progress'
import { Button } from '@/ui/components/button'
import {
  participantName,
  ParticipantLogo,
  routeName,
  RunRows,
} from './inspector'
import { edgeModels, orderTasks, taskTitle } from './model'
import { formatTopologyTime, type DemoClock } from './motion'
import { TopologyScene } from './scene'
import type {
  NodeVisualModel,
  TaskLayer,
  TopologyGraph,
  TopologySelection,
} from './types'

function FocusLabel({
  task,
  detail,
  now,
  approval,
  demo,
  select,
  onApproval,
  onDismiss,
}: {
  task: TaskRecord
  detail?: TaskRecord
  now: number
  approval?: TaskApproval
  demo: boolean
  select: (selection: TopologySelection) => void
  onApproval: (task: TaskRecord, approval: TaskApproval) => void
  onDismiss: (taskId: string, requestId: string) => void
}) {
  const { t } = useI18n()
  const steps = taskTimeline(
    detail?.events ?? [],
    task.cli_id,
  ).timeline.reverse()
  const running = steps.find((step) => step.state === 'running')
  const completed = steps.find((step) => step.state === 'completed')
  const current = task.state === 'running' ? running : undefined
  const step = current
    ? t('topology.currentStep', { step: current.title })
    : completed
      ? t('topology.lastStep', { step: completed.title })
      : undefined
  const issue = task.failure?.message || task.error
  const fallbackNotice = agentFallbackNotice(task.agent_fallback_reason)
  const start = Date.parse(task.started_at ?? task.created_at)
  const end = task.finished_at ? Date.parse(task.finished_at) : now
  const time = formatTopologyTime(
    Number.isFinite(end - start) ? end - start : 0,
  )
  const title = taskTitle(task) || t('topology.untitled')
  const status = approval
    ? t('topology.approvalPending')
    : taskStateName(task.state)

  return (
    <section
      className="topology-focus topology-anchor"
      data-topology-anchor="focus"
      data-state={task.state}
      data-approval={!!approval}
      aria-label={status}
    >
      <div className="topology-focus-status">
        <span className="topology-dot" />
        <span>{status}</span>
        <time>{time}</time>
        {approval && (
          <button
            type="button"
            className="topology-dismiss"
            aria-label={t('topology.dismissApproval')}
            title={t('topology.dismissApproval')}
            onClick={() => onDismiss(task.id, approval.request_id)}
          >
            <X size={12} />
          </button>
        )}
      </div>
      <button
        className="topology-focus-title"
        type="button"
        title={title}
        onClick={() => select({ kind: 'task', id: task.id })}
      >
        {title}
      </button>
      {approval ? (
        <div className="topology-focus-approval">
          <small title={approval.detail ?? undefined}>{approval.detail}</small>
          <button type="button" onClick={() => onApproval(task, approval)}>
            {t(demo ? 'topology.simulateApproval' : 'topology.openApproval')}
            {!demo && <ArrowUpRight size={12} />}
          </button>
        </div>
      ) : (
        (issue || step) && (
          <small className="topology-focus-step" title={issue || step}>
            {issue || step}
          </small>
        )
      )}
      {fallbackNotice && (
        <small className="topology-focus-fallback">{fallbackNotice}</small>
      )}
    </section>
  )
}

export function TopologyCanvas({
  graph,
  layer,
  selection,
  now,
  focus,
  detail,
  approval,
  demo,
  demoClock,
  scrubbing,
  select,
  resetRef,
  onApproval,
  onDismissApproval,
}: {
  graph: TopologyGraph
  layer: TaskLayer
  selection: TopologySelection
  now: number
  focus?: TaskRecord
  detail?: TaskRecord
  approval?: TaskApproval
  demo: boolean
  demoClock?: DemoClock
  scrubbing: boolean
  select: (selection: TopologySelection) => void
  resetRef: RefObject<(() => void) | null>
  onApproval: (task: TaskRecord, approval: TaskApproval) => void
  onDismissApproval: (taskId: string, requestId: string) => void
}) {
  const { t } = useI18n()
  const stage = useRef<HTMLDivElement>(null)
  const scene = useRef<TopologyScene | null>(null)
  const [fallback, setFallback] = useState(false)
  const participants = [...graph.participants.values()]
  const edges = edgeModels(graph, layer, selection, focus?.id)
  const states = new Map<string, NodeVisualModel['state']>()
  for (const { route, presentation } of edges) {
    for (const id of [route.sourceId, route.targetId]) {
      if (presentation.runningCount) states.set(id, 'running')
      else if (presentation.waitingCount && states.get(id) !== 'running')
        states.set(id, 'waiting')
    }
  }
  const nodes = participants.map((participant): NodeVisualModel => ({
    participant,
    state: states.get(participant.id) ?? 'idle',
    selected:
      selection?.kind === 'participant' && selection.id === participant.id,
  }))

  useLayoutEffect(() => {
    if (!stage.current || fallback) return
    let controller: TopologyScene
    try {
      controller = new TopologyScene(stage.current, select, () =>
        setFallback(true),
      )
    } catch {
      setFallback(true)
      return
    }
    resetRef.current = controller.reset
    scene.current = controller
    return () => {
      resetRef.current = null
      scene.current = null
      controller.dispose()
    }
  }, [select, resetRef, fallback])

  useLayoutEffect(() => {
    scene.current?.sync({
      nodes,
      edges,
      focusRouteId: focus && graph.runs.get(focus.id)?.routeId,
      demoClock,
      scrubbing,
    })
  })

  return (
    <div className="topology-stage" ref={stage} aria-label={t('nav.topology')}>
      {fallback ? (
        <div className="topology-fallback">
          <p>{t('topology.canvasUnavailable')}</p>
          <div className="topology-fallback-items">
            {participants.map((node) => (
              <Button
                key={node.id}
                size="sm"
                preset="secondary"
                onClick={() => select({ kind: 'participant', id: node.id })}
              >
                <ParticipantLogo participant={node} />
                {participantName(node)}
              </Button>
            ))}
          </div>
          <RunRows
            records={orderTasks(
              layer.records,
              new Set(approval && focus ? [focus.id] : []),
            )}
            layer={layer}
            select={select}
          />
        </div>
      ) : (
        <>
          <svg className="topology-leader" aria-hidden="true">
            <line />
          </svg>
          {nodes.map(({ participant: node, selected }) => {
            const name = participantName(node)
            return (
              <div key={node.id} data-kind={node.kind} data-cli={node.cliId}>
                <button
                  className="topology-node-icon topology-anchor"
                  type="button"
                  data-topology-anchor={`icon:${node.id}`}
                  aria-label={t('topology.participantLabel', {
                    name,
                    kind: t(`topology.${node.kind}`),
                  })}
                  aria-pressed={selected}
                  onClick={() => select({ kind: 'participant', id: node.id })}
                  onPointerEnter={() => scene.current?.setHover(node.id)}
                  onPointerLeave={() => scene.current?.setHover()}
                  onFocus={() => scene.current?.setHover(node.id)}
                  onBlur={() => scene.current?.setHover()}
                >
                  {node.kind === 'preset' ? (
                    <ParticipantLogo participant={node} />
                  ) : node.cliId === 'hermes' ? (
                    <img src="/brands/hermes.svg" alt="" draggable={false} />
                  ) : node.cliId === 'zcode' ? (
                    <span className="topology-zcode-mark" aria-hidden="true" />
                  ) : (
                    <ParticipantLogo participant={node} />
                  )}
                </button>
                <span
                  className="topology-node-name topology-anchor"
                  data-topology-anchor={node.id}
                  data-selected={selected}
                  title={name}
                >
                  <span className="topology-node-title">{name}</span>
                  {node.kind === 'caller' && (
                    <small>{t('topology.caller')}</small>
                  )}
                </span>
              </div>
            )
          })}
          {edges.map(({ route, presentation, emphasis }) => {
            const count = presentation.activeTaskIds.length
            return (
              <button
                className={
                  count > 1
                    ? 'topology-route-count topology-anchor'
                    : 'topology-route-count topology-route-keyboard topology-anchor'
                }
                type="button"
                key={route.id}
                data-topology-anchor={route.id}
                aria-label={
                  count > 1
                    ? t('topology.routeCount', {
                        route: routeName(graph, route),
                        count,
                      })
                    : routeName(graph, route)
                }
                aria-pressed={
                  selection?.kind === 'route' && selection.id === route.id
                }
                data-emphasis={emphasis}
                onClick={() => select({ kind: 'route', id: route.id })}
              >
                {count > 1 ? count : <ArrowUpRight size={12} />}
              </button>
            )
          })}
          {focus && (
            <FocusLabel
              task={focus}
              detail={detail}
              now={now}
              approval={approval}
              demo={demo}
              select={select}
              onApproval={onApproval}
              onDismiss={onDismissApproval}
            />
          )}
        </>
      )}
    </div>
  )
}
