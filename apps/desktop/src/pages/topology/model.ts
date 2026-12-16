import type { Snapshot } from '@/api'
import type {
  AgentConfig,
  CliId,
  McpClientStatus,
  TaskRecord,
} from '@/bindings'
import { cliIds, cliNames } from '@/lib/cli-labels'
import { isTaskActive } from '@/lib/task-labels'
import { terminalState } from './motion'
import type {
  EdgeVisualModel,
  NodeState,
  Participant,
  ParticipantId,
  RunRelation,
  RoutePresentation,
  RouteState,
  TaskFilter,
  TaskLayer,
  TopologyGraph,
  TopologyRoute,
  TopologySelection,
} from './types'

const aliases = new Map<string, CliId>([
  ...cliIds.flatMap((id): [string, CliId][] => [
    [id, id],
    [cliNames[id].toLowerCase(), id],
  ]),
  ['codex-cli', 'codex'],
  ['codex cli', 'codex'],
  ['codex desktop', 'codex'],
  ['agy', 'antigravity'],
  ['antigravity cli', 'antigravity'],
  ['claude-code', 'claude'],
  ['claude code cli', 'claude'],
  ['claude code desktop', 'claude'],
  ['dsh', 'deepseek'],
])

export const providerId = (id: CliId): ParticipantId => `provider:${id}`
export const presetId = (id: string): ParticipantId => `preset:${id}`
export const summaryNodeId = (id: CliId): ParticipantId =>
  `system:context_summary:${id}`

export function relationForTask(task: TaskRecord): RunRelation {
  if (task.kind === 'context_summary') return 'context_summary'
  if (task.parent_task_id) return 'resume'
  return task.handoff ? 'handoff' : 'dispatch'
}

export function linkedSummaryIds(records: TaskRecord[]) {
  return new Set(
    records.flatMap((task) => {
      const id = task.handoff?.summary_task_id
      return id && relationForTask(task) === 'handoff' ? [id] : []
    }),
  )
}

function boundPreset(
  id: string,
  cli: CliId,
  configs?: ReadonlyMap<string, AgentConfig>,
) {
  const config = configs?.get(id)
  return presetId(config && config.cli_id !== cli ? `${id}@${cli}` : id)
}

export function executionTarget(
  task: TaskRecord,
  configs?: ReadonlyMap<string, AgentConfig>,
) {
  if (task.kind === 'context_summary') return summaryNodeId(task.cli_id)
  return task.agent_id && !task.agent_fallback_reason
    ? boundPreset(task.agent_id, task.cli_id, configs)
    : providerId(task.cli_id)
}

function topologyPresets(
  records: TaskRecord[],
  configs: ReadonlyMap<string, AgentConfig>,
) {
  const presets = new Map<ParticipantId, Participant>()
  function add(id: string, cliId: CliId, name?: string) {
    const key = boundPreset(id, cliId, configs)
    if (presets.has(key)) return
    const config = configs.get(id)
    const preset = config?.cli_id === cliId ? config : undefined
    presets.set(key, {
      id: key,
      kind: 'preset',
      name: preset?.name || name || config?.name || id,
      cliId,
      parentId: providerId(cliId),
      preset,
    })
  }

  for (const agent of configs.values())
    if (agent.enabled) add(agent.id, agent.cli_id)
  for (const task of records) {
    if (task.agent_id && executionTarget(task, configs).startsWith('preset:'))
      add(task.agent_id, task.cli_id, task.agent_name)
    const handoff = task.handoff
    if (relationForTask(task) === 'handoff' && handoff?.source_agent_id)
      add(
        handoff.source_agent_id,
        handoff.source_cli_id,
        handoff.source_agent_name,
      )
  }
  return presets
}

export function callerParticipant(caller?: string | null): Participant {
  const name = caller?.trim()
  const normalized = name?.toLowerCase() ?? ''
  const cliId = aliases.get(normalized)
  return {
    id: cliId
      ? `caller:${cliId}`
      : name
        ? `caller:custom:${normalized}`
        : 'caller:unknown',
    kind: 'caller',
    cliId,
    name: cliId ? cliNames[cliId] : name,
  }
}

export function topologyGraph(
  records: TaskRecord[],
  snapshot: Snapshot | null,
  clients: McpClientStatus[],
  callerSeeds: string[] = [],
  agents = snapshot?.settings.agents ?? [],
): TopologyGraph {
  const graph: TopologyGraph = {
    participants: new Map(),
    routes: new Map(),
    runs: new Map(),
  }
  const activeProviders = new Set<CliId>()
  const configs = new Map(agents.map((agent) => [agent.id, agent]))
  const presets = topologyPresets(records, configs)
  for (const { cliId } of presets.values())
    if (cliId) activeProviders.add(cliId)
  for (const task of records) {
    activeProviders.add(task.cli_id)
    if (relationForTask(task) === 'handoff' && task.handoff)
      activeProviders.add(task.handoff.source_cli_id)
  }
  for (const cliId of cliIds) {
    if (!activeProviders.has(cliId)) continue
    const status = snapshot?.clis.find((item) => item.config.id === cliId)
    const config =
      snapshot?.settings.clis.find((item) => item.id === cliId) ??
      status?.config
    const mcp = clients.find((item) => item.id === cliId)
    const id = providerId(cliId)
    graph.participants.set(id, {
      id,
      kind: 'provider',
      name: cliNames[cliId],
      cliId,
      execution: config && {
        config,
        status,
        ready: !!(config.enabled && status?.startup_verified),
      },
      mcp,
    })
  }
  for (const [id, preset] of presets) graph.participants.set(id, preset)

  const callers = new Map<ParticipantId, Participant>()
  const businessRecords = records.filter(
    (task) => task.kind !== 'context_summary',
  )
  for (const client of clients) {
    if (client.state !== 'installed') continue
    const caller = callerParticipant(client.id)
    callers.set(caller.id, { ...caller, mcp: client })
  }
  for (const name of callerSeeds) {
    const caller = callerParticipant(name)
    callers.set(caller.id, {
      ...caller,
      mcp:
        callers.get(caller.id)?.mcp ??
        clients.find((item) => item.id === caller.cliId),
    })
  }
  for (const task of businessRecords) {
    const caller = callerParticipant(task.caller)
    callers.set(caller.id, {
      ...caller,
      mcp:
        callers.get(caller.id)?.mcp ??
        clients.find((item) => item.id === caller.cliId),
    })
  }
  const runCallers = new Set(
    businessRecords.map(({ caller }) => callerParticipant(caller).id),
  )
  const ordered = [...callers.values()].sort((a, b) => a.id.localeCompare(b.id))
  const overflow = new Set(
    ordered.length > 4
      ? ordered
          .filter(({ id }) => !runCallers.has(id))
          .slice(Math.max(0, 3 - runCallers.size))
          .map(({ id }) => id)
      : [],
  )
  for (const caller of ordered)
    if (!overflow.has(caller.id)) graph.participants.set(caller.id, caller)
  const otherId: ParticipantId = 'caller:other'
  if (overflow.size)
    graph.participants.set(otherId, {
      id: otherId,
      kind: 'caller',
      otherCount: overflow.size,
    })

  function addRun(
    task: TaskRecord,
    route: TopologyRoute,
    callerId: ParticipantId,
    handoffSourceId?: ParticipantId,
  ) {
    const aggregate = graph.routes.get(route.id) ?? route
    aggregate.taskIds.push(task.id)
    graph.routes.set(route.id, aggregate)
    graph.runs.set(task.id, {
      task,
      routeId: route.id,
      callerId,
      handoffSourceId,
    })
  }
  const summaries = new Map(
    records
      .filter((task) => task.kind === 'context_summary')
      .map((task) => [task.id, task]),
  )
  for (const task of businessRecords) {
    const caller = callerParticipant(task.caller).id
    const { handoffSourceId, route } = runRoute(task, caller, configs)
    const handoff = task.handoff
    const summary =
      route.relation === 'handoff' && handoff?.summary_task_id
        ? summaries.get(handoff.summary_task_id)
        : undefined
    const status = handoff?.summary_status
    const original = route.relation === 'handoff' && status === 'fallback'
    if (
      summary &&
      handoffSourceId &&
      summary.summary_origin?.target_task_id === task.id &&
      summary.summary_origin.source_task_id === handoff?.source_task_id
    ) {
      const id = summaryNodeId(summary.cli_id)
      graph.participants.set(id, { id, kind: 'system', cliId: summary.cli_id })
      const bypassed = status !== 'pending' && status !== 'summarized'
      addRun(
        summary,
        {
          id: JSON.stringify([handoffSourceId, id, 'context_summary', bypassed]),
          sourceId: handoffSourceId,
          targetId: id,
          relation: 'context_summary',
          taskIds: [],
          summaryFlow: bypassed ? 'bypassed' : undefined,
        },
        caller,
        handoffSourceId,
      )
      if (!bypassed) {
        addRun(
          task,
          {
            ...route,
            id: JSON.stringify([id, route.targetId, 'context_summary']),
            sourceId: id,
            relation: 'context_summary',
          },
          caller,
          handoffSourceId,
        )
        continue
      }
    }
    addRun(
      task,
      original
        ? {
            ...route,
            id: JSON.stringify([route.sourceId, route.targetId, route.relation, 'original']),
            summaryFlow: 'original',
          }
        : route,
      caller,
      handoffSourceId,
    )
  }
  return graph
}

export function runRoute(
  task: TaskRecord,
  callerId = callerParticipant(task.caller).id,
  configs?: ReadonlyMap<string, AgentConfig>,
) {
  const targetId = executionTarget(task, configs)
  const handoff = task.handoff
  const handoffSourceId =
    handoff &&
    (handoff.source_agent_id
      ? boundPreset(handoff.source_agent_id, handoff.source_cli_id, configs)
      : providerId(handoff.source_cli_id))
  const relation = relationForTask(task)
  const sourceId =
    relation === 'handoff' && handoffSourceId ? handoffSourceId : callerId
  return {
    handoffSourceId,
    route: {
      id: JSON.stringify([sourceId, targetId, relation]),
      sourceId,
      targetId,
      relation,
      taskIds: [] as string[],
    },
  }
}

export function pendingApprovals(
  task: TaskRecord,
  detail: TaskRecord | undefined,
  now: number,
  fresh: boolean,
) {
  if (
    !fresh ||
    task.state !== 'waiting_input' ||
    detail?.id !== task.id ||
    detail.session_id !== task.session_id ||
    detail.state !== 'waiting_input' ||
    !(Date.parse(detail.updated_at) >= Date.parse(task.updated_at))
  )
    return []
  return (detail.approvals ?? [])
    .filter((approval) => {
      const expiry = Date.parse(approval.expires_at)
      return (
        !!approval.request_id &&
        !!approval.detail?.trim() &&
        approval.decision == null &&
        Number.isFinite(expiry) &&
        expiry > now
      )
    })
    .sort((a, b) => Date.parse(a.expires_at) - Date.parse(b.expires_at))
}

export function taskMatchesFilter(task: TaskRecord, filter: TaskFilter) {
  if (filter === 'all') return isTaskActive(task.state)
  if (filter === 'running')
    return task.state === 'running' || task.state === 'starting'
  return task.state === (filter === 'waiting' ? 'waiting_input' : 'queued')
}

export function taskCounts(
  tasks: TaskRecord[],
  approvals: ReadonlySet<string>,
) {
  const counts = { running: 0, queued: 0, waiting: 0, all: 0, approvals: 0 }
  for (const task of tasks) {
    if (!isTaskActive(task.state)) continue
    counts.all++
    for (const filter of ['running', 'queued', 'waiting'] as const) {
      if (taskMatchesFilter(task, filter)) counts[filter]++
    }
    if (task.state === 'waiting_input' && approvals.has(task.id))
      counts.approvals++
  }
  return counts
}

export function topologyCounts(
  live: TaskRecord[],
  layer: TaskLayer,
  demo: boolean,
  approvals: ReadonlySet<string>,
) {
  const counts = taskCounts(
    layer.records.filter(({ id }) => !layer.verifying.has(id)),
    approvals,
  )
  return {
    counts,
    realWaiting: demo
      ? live.filter(({ state }) => state === 'waiting_input').length
      : 0,
  }
}

export function taskTitle(task: TaskRecord) {
  return task.prompt
    .replace(/^\s*(?:\x60{3,}|~{3,}).*$/gm, '')
    .replace(/!?\[([^\]]*)\]\([^)]+\)/g, '$1')
    .replace(/^\s*(?:#{1,6}\s+|>\s*|[-+*]\s+|\d+\.\s+)/gm, '')
    .replace(/(\*{1,3}|_{1,3}|~~)(?=\S)(.+?)\1/g, '$2')
    .replace(/\x60+/g, '')
    .trim()
    .replace(/\s+/g, ' ')
}

export function matchesSelection(
  graph: TopologyGraph,
  id: string,
  selection: TopologySelection,
) {
  const run = graph.runs.get(id)
  if (!run) return false
  if (!selection || selection.kind === 'filter')
    return !selection || taskMatchesFilter(run.task, selection.id)
  if (selection.kind === 'task') return id === selection.id
  if (selection.kind === 'route') return run.routeId === selection.id
  const route = graph.routes.get(run.routeId)
  if (!route) return false
  if (route.sourceId === selection.id || route.targetId === selection.id)
    return true
  if (selection.id.startsWith('preset:')) return false
  return (
    run.callerId === selection.id ||
    graph.participants.get(route.sourceId)?.parentId === selection.id ||
    graph.participants.get(route.targetId)?.parentId === selection.id
  )
}

function routeTouches(
  graph: TopologyGraph,
  route: TopologyRoute,
  participant: ParticipantId,
) {
  return [route.sourceId, route.targetId].some(
    (id) => id === participant || graph.participants.get(id)?.parentId === participant,
  )
}

export function focusedChain(
  graph: TopologyGraph,
  focus: TopologySelection,
  hasActiveRoutes: boolean,
) {
  if (!focus || focus.kind === 'filter') return
  const routes = new Set<string>()
  const participants = new Set<ParticipantId>()
  const addParticipant = (id: ParticipantId) => {
    participants.add(id)
    const parent = graph.participants.get(id)?.parentId
    if (parent) participants.add(parent)
  }
  const seeds: string[] = []
  if (focus.kind === 'participant') {
    if (!graph.participants.has(focus.id)) return
    addParticipant(focus.id)
    for (const route of graph.routes.values())
      if (routeTouches(graph, route, focus.id))
        seeds.push(...route.taskIds)
    if (!seeds.length && !hasActiveRoutes) return
  } else if (focus.kind === 'route') {
    const route = graph.routes.get(focus.id)
    if (!route) return
    seeds.push(...route.taskIds)
  } else {
    if (!graph.runs.has(focus.id)) return
    seeds.push(focus.id)
  }

  const groups = new Map<string, string[]>()
  const links = new Map<string, string[]>()
  for (const { task } of graph.runs.values()) {
    const keys = [
      task.id,
      task.parent_task_id,
      task.handoff?.source_task_id,
      relationForTask(task) === 'handoff' ? task.handoff?.summary_task_id : undefined,
      task.summary_origin?.source_task_id,
      task.summary_origin?.target_task_id,
    ]
      .filter(Boolean)
      .map((id) => `task:${id}`)
    for (const id of [task.session_id, task.handoff?.source_session_id])
      if (id) keys.push(`session:${id}`)
    links.set(task.id, keys)
    for (const key of keys) {
      const group = groups.get(key) ?? []
      group.push(task.id)
      groups.set(key, group)
    }
  }
  const pending = new Set(seeds)
  for (const id of pending) {
    const run = graph.runs.get(id)
    const route = run && graph.routes.get(run.routeId)
    if (!route) continue
    routes.add(route.id)
    addParticipant(route.sourceId)
    addParticipant(route.targetId)
    for (const key of links.get(id) ?? []) {
      for (const related of groups.get(key) ?? []) pending.add(related)
      groups.delete(key)
    }
  }
  return { participants, routes }
}

const nodePriority: NodeState[] = [
  'approval',
  'waiting',
  'running',
  'cancelling',
  'queued',
  'verifying',
  'failed',
  'succeeded',
  'idle',
]

export function executionStates(
  graph: TopologyGraph,
  layer: TaskLayer,
  approvals: ReadonlySet<string>,
) {
  const states = new Map<ParticipantId, NodeState>()
  for (const { task, routeId } of graph.runs.values()) {
    const route = graph.routes.get(routeId)
    if (!route || route.summaryFlow === 'bypassed') continue
    const state = task.state
    const status: NodeState = layer.verifying.has(task.id)
      ? 'verifying'
      : state === 'waiting_input'
        ? approvals.has(task.id)
          ? 'approval'
          : 'waiting'
        : state === 'starting'
          ? 'running'
          : state === 'interrupted'
            ? 'failed'
            : state === 'cancelled'
              ? 'idle'
              : state
    const current = states.get(route.targetId) ?? 'idle'
    if (nodePriority.indexOf(status) < nodePriority.indexOf(current))
      states.set(route.targetId, status)
  }
  return states
}

export function visibleParticipants(
  graph: TopologyGraph,
  limit: number,
  expanded: ReadonlySet<ParticipantId>,
  selection: TopologySelection,
) {
  const engaged = new Set(
    [...graph.routes.values()].flatMap(({ sourceId, targetId }) => [
      sourceId,
      targetId,
    ]),
  )
  if (selection?.kind === 'participant') engaged.add(selection.id)
  const visible: Participant[] = []
  const collapsed = new Map<ParticipantId, number>()
  const counts = new Map<ParticipantId, number>()
  for (const { id, parentId } of graph.participants.values())
    if (parentId && engaged.has(id))
      counts.set(parentId, (counts.get(parentId) ?? 0) + 1)
  for (const participant of graph.participants.values()) {
    const { id, parentId } = participant
    const count = parentId ? (counts.get(parentId) ?? 0) : 0
    if (
      parentId &&
      !engaged.has(id) &&
      !expanded.has(parentId) &&
      count >= limit
    ) {
      collapsed.set(parentId, (collapsed.get(parentId) ?? 0) + 1)
    } else {
      visible.push(participant)
      if (parentId && !engaged.has(id)) counts.set(parentId, count + 1)
    }
  }
  return { visible, collapsed }
}

function priority(task: TaskRecord, approvals: ReadonlySet<string>) {
  if (approvals.has(task.id)) return 0
  if (task.state === 'failed' || task.state === 'interrupted') return 1
  if (task.state === 'waiting_input') return 2
  if (task.state === 'running' || task.state === 'starting') return 3
  if (task.state === 'cancelling') return 4
  if (task.state === 'queued') return 5
  return 6
}

export function orderTasks(
  tasks: TaskRecord[],
  approvals: ReadonlySet<string>,
) {
  return [...tasks].sort(
    (a, b) =>
      priority(a, approvals) - priority(b, approvals) ||
      (b.created_at ?? '').localeCompare(a.created_at ?? '') ||
      a.id.localeCompare(b.id),
  )
}

export function focusQueue(
  layer: TaskLayer,
  approvals: ReadonlySet<string>,
) {
  return orderTasks(
    layer.records.filter(
      (task) => task.kind !== 'context_summary' && !layer.verifying.has(task.id),
    ),
    approvals,
  )
}

export function focusIndex(
  queue: TaskRecord[],
  graph: TopologyGraph,
  selection: TopologySelection,
  pagedId?: string,
) {
  const paged = queue.findIndex(({ id }) => id === pagedId)
  if (paged >= 0) return paged
  const related = queue.findIndex(({ id }) => {
    if (selection?.kind !== 'participant')
      return matchesSelection(graph, id, selection)
    const route = graph.routes.get(graph.runs.get(id)?.routeId ?? '')
    return route && routeTouches(graph, route, selection.id)
  })
  return Math.max(0, related)
}

export function turnFocusPage(queue: TaskRecord[], index: number, step: -1 | 1) {
  if (!queue.length) return
  return queue[(index + step + queue.length) % queue.length]?.id
}

export function routePresentation(
  tasks: TaskRecord[],
  layer: TaskLayer,
): RoutePresentation {
  const active = tasks.filter(
    (task) => !layer.verifying.has(task.id) && isTaskActive(task.state),
  )
  const count = (state: TaskRecord['state']) =>
    active.filter((task) => task.state === state).length
  const running = count('running')
  const starting = count('starting')
  const waitingCount = count('waiting_input')
  const queuedCount = count('queued')
  const cancellingCount = count('cancelling')
  const feedback = tasks
    .filter((task) => !layer.verifying.has(task.id) && terminalState(task.state))
    .sort(
      (a, b) =>
        (layer.motion.get(b.id)?.finishedAt ?? -Infinity) -
        (layer.motion.get(a.id)?.finishedAt ?? -Infinity),
    )
  const terminal = feedback[0]
  const verifying = tasks.some(({ id }) => layer.verifying.has(id))
  const primaryState: RouteState = running
    ? 'running'
    : starting
      ? 'starting'
      : waitingCount
        ? 'waiting'
        : cancellingCount
          ? 'cancelling'
          : queuedCount
            ? 'queued'
            : verifying
              ? 'verifying'
              : terminal && terminalState(terminal.state)
                ? terminal.state
                : 'verifying'
  const transition =
    primaryState === 'verifying'
      ? undefined
      : [...active, ...(terminal ? [terminal] : [])]
          .flatMap(({ id }) => {
            const entry = layer.motion.get(id)?.transition
            return entry &&
              !(entry.kind === 'pause' && primaryState !== 'waiting')
              ? [entry]
              : []
          })
          .sort((a, b) => b.at - a.at)[0]
  return {
    primaryState,
    runningCount: running + starting,
    waitingCount,
    queuedCount,
    cancellingCount,
    activeTaskIds: active.map(({ id }) => id),
    feedbackCount: feedback.length,
    transition,
  }
}

export function edgeModels(
  graph: TopologyGraph,
  layer: TaskLayer,
  selection: TopologySelection,
  chain?: ReturnType<typeof focusedChain>,
): EdgeVisualModel[] {
  return [...graph.routes.values()].map((route) => {
    const tasks = route.taskIds.flatMap((id) => {
      const run = graph.runs.get(id)
      return run ? [run.task] : []
    })
    const filtered = selection?.kind === 'filter'
    const related = filtered &&
      route.taskIds.some((id) => matchesSelection(graph, id, selection))
    const emphasis = chain
          ? chain.routes.has(route.id)
            ? 'selected'
            : 'muted'
          : filtered && !related
            ? 'muted'
            : 'normal'
    return {
      route,
      presentation: routePresentation(tasks, layer),
      emphasis,
    }
  })
}
