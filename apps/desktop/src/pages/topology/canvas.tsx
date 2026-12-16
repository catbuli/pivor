import {
  useLayoutEffect,
  useRef,
  useState,
  type FocusEvent,
  type RefObject,
  type ReactNode,
} from 'react'
import { ArrowUpRight } from 'lucide-react'
import { useI18n } from '@/i18n'
import { Button } from '@/ui/components/button'
import { relationMark } from './focus-card'
import {
  participantName,
  ParticipantLogo,
  routeName,
  RunRows,
} from './inspector'
import {
  edgeModels,
  executionStates,
  focusedChain,
  orderTasks,
  visibleParticipants,
} from './model'
import { terminalState, type DemoClock } from './motion'
import { PresetIcon, PresetStatus } from './preset-icon'
import { TopologyScene } from './scene'
import type {
  NodeVisualModel,
  ParticipantId,
  TaskLayer,
  TopologyGraph,
  TopologySelection,
} from './types'

export function TopologyCanvas({
  graph,
  layer,
  selection,
  hovered,
  approvalIds,
  demoClock,
  scrubbing,
  select,
  hover,
  resetRef,
  children,
}: {
  graph: TopologyGraph
  layer: TaskLayer
  selection: TopologySelection
  hovered: TopologySelection
  approvalIds: ReadonlySet<string>
  demoClock?: DemoClock
  scrubbing: boolean
  select: (selection: TopologySelection) => void
  hover: (selection: TopologySelection) => void
  resetRef: RefObject<(() => void) | null>
  children?: ReactNode
}) {
  const { t } = useI18n()
  const stage = useRef<HTMLDivElement>(null)
  const scene = useRef<TopologyScene | null>(null)
  const [fallback, setFallback] = useState(false)
  const [limit, setLimit] = useState(10)
  const [expanded, setExpanded] = useState<ReadonlySet<ParticipantId>>(
    new Set(),
  )
  const { visible: participants } = visibleParticipants(
    graph,
    limit,
    expanded,
    selection,
  )
  const { collapsed } = visibleParticipants(graph, limit, new Set(), selection)
  const active = layer.records.some(({ state }) => !terminalState(state))
  const chain =
    focusedChain(graph, hovered, active) ??
    focusedChain(graph, selection, active)
  const edges = edgeModels(graph, layer, selection, chain)
  const mutedParticipants = chain
    ? new Set(
        participants
          .map(({ id }) => id)
          .filter((id) => !chain.participants.has(id)),
      )
    : undefined
  const states = executionStates(graph, layer, approvalIds)

  useLayoutEffect(() => {
    const element = stage.current
    if (!element) return
    const measure = () =>
      setLimit(
        element.clientWidth >= 960 ? 10 : element.clientWidth >= 640 ? 8 : 5,
      )
    const observer = new ResizeObserver(measure)
    measure()
    observer.observe(element)
    return () => observer.disconnect()
  }, [])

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
      controller = new TopologyScene(
        stage.current,
        select,
        () => setFallback(true),
        hover,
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
  }, [select, hover, resetRef, fallback])

  useLayoutEffect(() => {
    scene.current?.sync({
      nodes,
      edges,
      demoClock,
      scrubbing,
      selection,
      mutedParticipants,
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
                onPointerEnter={() => hover({ kind: 'participant', id: node.id })}
                onPointerLeave={() => hover(null)}
                data-muted={mutedParticipants?.has(node.id) ?? false}
              >
                <ParticipantLogo participant={node} />
                {participantName(node)}
              </Button>
            ))}
          </div>
          <RunRows
            records={orderTasks(layer.records, approvalIds)}
            layer={layer}
            select={select}
            hover={hover}
          />
        </div>
      ) : (
        <>
          {nodes.map(({ participant: node, selected, state }) => {
            const name = participantName(node)
            const label = t('topology.participantLabel', {
              name,
              kind: t(`topology.${node.kind}`),
            })
            const interactions = {
              onClick: () => select({ kind: 'participant', id: node.id }),
              onPointerEnter: () =>
                scene.current?.setHover({ kind: 'participant', id: node.id }),
              onPointerLeave: () => scene.current?.setHover(),
              onFocus: (event: FocusEvent<HTMLElement>) => {
                if (event.currentTarget.matches(':focus-visible'))
                  scene.current?.setFocus(node.id)
              },
              onBlur: () => scene.current?.setFocus(),
            }
            if (node.kind === 'preset') {
              return (
                <button
                  key={node.id}
                  className="topology-preset-button topology-anchor"
                  type="button"
                  data-kind="preset"
                  data-topology-anchor={`icon:${node.id}`}
                  data-state={state}
                  data-muted={mutedParticipants?.has(node.id) ?? false}
                  aria-label={t('topology.presetLabel', {
                    label,
                    state: t(`topology.node.${state}`),
                  })}
                  aria-pressed={selected}
                  title={name}
                  {...interactions}
                >
                  <span className="topology-preset-hitbox">
                    <PresetIcon />
                    <PresetStatus state={state} />
                  </span>
                  <span className="topology-preset-name">{name}</span>
                </button>
              )
            }
            const hidden = collapsed.get(node.id)
            const open = expanded.has(node.id)
            return (
              <div key={node.id} data-kind={node.kind} data-cli={node.cliId}>
                <button
                  className="topology-node-icon topology-anchor"
                  type="button"
                  data-topology-anchor={`icon:${node.id}`}
                  data-state={state}
                  data-muted={mutedParticipants?.has(node.id) ?? false}
                  aria-label={label}
                  aria-pressed={selected}
                  {...interactions}
                >
                  {node.kind === 'system' ? (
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
                  data-muted={mutedParticipants?.has(node.id) ?? false}
                  title={name}
                >
                  <span className="topology-provider-caption">
                    <span className="topology-node-title">{name}</span>
                    {hidden && (
                      <button
                        type="button"
                        className="topology-preset-overflow"
                        aria-label={t(
                          open ? 'topology.hideAgents' : 'topology.showAgents',
                          { count: hidden },
                        )}
                        aria-expanded={open}
                        onClick={() =>
                          setExpanded((previous) => {
                            const next = new Set(previous)
                            if (next.has(node.id)) next.delete(node.id)
                            else next.add(node.id)
                            return next
                          })
                        }
                        onPointerEnter={interactions.onPointerEnter}
                        onPointerLeave={interactions.onPointerLeave}
                        onFocus={interactions.onFocus}
                        onBlur={interactions.onBlur}
                      >
                        {open ? '−' : '+'}
                        {hidden}
                      </button>
                    )}
                  </span>
                  {node.kind === 'caller' && (
                    <small>{t('topology.caller')}</small>
                  )}
                </span>
              </div>
            )
          })}
          {edges.map(({ route, presentation, emphasis }) => {
            const activeCount = presentation.activeTaskIds.length
            const verifying = presentation.primaryState === 'verifying'
            const feedbackCount =
              activeCount || verifying ? 0 : presentation.feedbackCount
            const count = activeCount || feedbackCount
            const relation = t(route.summaryFlow === 'bypassed' ? 'topology.summaryBypassed' : `topology.${route.relation}`)
            const showBadge = route.relation !== 'dispatch' || count > 1
            const label = `${relation} · ${routeName(graph, route)}`
            const badgeState = route.summaryFlow === 'bypassed' ? undefined : verifying
              ? t('topology.routeVerifying')
              : feedbackCount
                ? t('topology.routeFeedback')
                : undefined
            const accessibleLabel = feedbackCount
              ? t('topology.routeFeedbackCount', {
                  route: label,
                  count: feedbackCount,
                })
              : activeCount > 1
                ? t('topology.routeCount', { route: label, count: activeCount })
                : badgeState
                  ? `${label} · ${badgeState}`
                  : label
            return (
              <button
                className={
                  showBadge
                    ? 'topology-route-count topology-anchor'
                    : 'topology-route-count topology-route-keyboard topology-anchor'
                }
                type="button"
                key={route.id}
                data-topology-anchor={route.id}
                aria-label={accessibleLabel}
                aria-pressed={
                  selection?.kind === 'route' && selection.id === route.id
                }
                data-emphasis={emphasis}
                data-relation={route.relation}
                data-summary-flow={route.summaryFlow}
                onClick={() => select({ kind: 'route', id: route.id })}
                onPointerEnter={() => hover({ kind: 'route', id: route.id })}
                onPointerLeave={() => hover(null)}
              >
                {showBadge ? (
                  <>
                    {relationMark[route.relation]} {relation}
                    {badgeState ? ` · ${badgeState}` : ''}
                    {count > 1 ? ` ×${count}` : ''}
                  </>
                ) : (
                  <ArrowUpRight size={12} />
                )}
              </button>
            )
          })}
        </>
      )}
      {children}
    </div>
  )
}
