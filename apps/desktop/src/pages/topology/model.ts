import type { Snapshot } from '@/api'
import type { CliId, McpClientStatus, TaskRecord } from '@/bindings'
import { cliIds, cliNames } from '@/lib/cli-labels'
import { isTaskActive } from '@/lib/task-labels'
import { focusHoldMs, terminalState } from './motion'
import type {
  EdgeVisualModel,
  Participant,
  ParticipantId,
  RunRelation,
  RoutePresentation,
  RouteState,
  TaskFilter,
  TaskLayer,
  TopologyGraph,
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

function topologyPresets(records: TaskRecord[], snapshot: Snapshot | null) {
  const presets = new Map<ParticipantId, Participant>()
  const configs = new Map(
    (snapshot?.settings.agents ?? []).map((agent) => [agent.id, agent]),
  )

  function add(id: string, cliId: CliId, name?: string) {
    const key = presetId(id)
    if (presets.has(key)) return
    const preset = configs.get(id)
    const boundCli = preset?.cli_id ?? cliId
    presets.set(key, {
      id: key,
      kind: 'preset',
      name: preset?.name || name || id,
      cliId: boundCli,
      parentId: providerId(boundCli),
      preset,
    })
  }

  for (const agent of configs.values())
    if (agent.enabled) add(agent.id, agent.cli_id)
  for (const task of records) {
    if (task.agent_id) add(task.agent_id, task.cli_id, task.agent_name)
    if (task.handoff?.source_agent_id)
      add(
        task.handoff.source_agent_id,
        task.handoff.source_cli_id,
        task.handoff.source_agent_name,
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
): TopologyGraph {
  const graph: TopologyGraph = {
    participants: new Map(),
    routes: new Map(),
    runs: new Map(),
  }
  const activeProviders = new Set<CliId>()
  const presets = topologyPresets(records, snapshot)
  for (const { cliId } of presets.values())
    if (cliId) activeProviders.add(cliId)
  for (const task of records) {
    activeProviders.add(task.cli_id)
    if (!task.parent_task_id && task.handoff)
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
  for (const task of records) {
    const caller = callerParticipant(task.caller)
    callers.set(caller.id, {
      ...caller,
      mcp:
        callers.get(caller.id)?.mcp ??
        clients.find((item) => item.id === caller.cliId),
    })
  }
  const activeCallers = new Set(
    records
      .filter(({ state }) => isTaskActive(state))
      .map(({ caller }) => callerParticipant(caller).id),
  )
  const ordered = [...callers.values()].sort(
    (a, b) =>
      (callers.size > 4
        ? Number(activeCallers.has(b.id)) - Number(activeCallers.has(a.id))
        : 0) || a.id.localeCompare(b.id),
  )
  const overflow = new Set(
    ordered.length > 4 ? ordered.slice(3).map(({ id }) => id) : [],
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

  for (const task of records) {
    const origin = callerParticipant(task.caller).id
    const caller = overflow.has(origin) ? otherId : origin
    const { handoffSourceId, route } = runRoute(task, caller)
    const aggregate = graph.routes.get(route.id) ?? route
    aggregate.taskIds.push(task.id)
    graph.routes.set(route.id, aggregate)
    graph.runs.set(task.id, {
      task,
      routeId: route.id,
      callerId: caller,
      handoffSourceId,
    })
  }
  return graph
}

export function runRoute(
  task: TaskRecord,
  callerId = callerParticipant(task.caller).id,
) {
  const targetId =
    task.agent_id && !task.agent_fallback_reason
      ? presetId(task.agent_id)
      : providerId(task.cli_id)
  const handoff = task.handoff
  const handoffSourceId =
    handoff &&
    (handoff.source_agent_id
      ? presetId(handoff.source_agent_id)
      : providerId(handoff.source_cli_id))
  const relation: RunRelation = task.parent_task_id
    ? 'resume'
    : handoffSourceId
      ? 'handoff'
      : 'dispatch'
  const sourceId =
    relation === 'resume' ? targetId : (handoffSourceId ?? callerId)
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
  return (
    run.callerId === selection.id ||
    route?.sourceId === selection.id ||
    route?.targetId === selection.id ||
    providerId(run.task.cli_id) === selection.id ||
    (!!route &&
      (graph.participants.get(route.sourceId)?.parentId === selection.id ||
        graph.participants.get(route.targetId)?.parentId === selection.id)) ||
    (selection.id.startsWith('preset:') &&
      (run.handoffSourceId === selection.id ||
        (!!run.task.agent_id && presetId(run.task.agent_id) === selection.id)))
  )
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

export type Focus = { id: string; since: number }

export function focusTask(
  graph: TopologyGraph,
  layer: TaskLayer,
  selection: TopologySelection,
  now: number,
  approvals: ReadonlySet<string> = new Set(),
  current?: Focus,
): Focus | undefined {
  const candidates = orderTasks(
    layer.records.filter(
      (task) =>
        !layer.verifying.has(task.id) &&
        matchesSelection(graph, task.id, selection) &&
        (selection || (task.state !== 'queued' && task.state !== 'cancelled')),
    ),
    approvals,
  )
  const best = candidates[0]
  if (!best) return undefined
  const held = current && candidates.find(({ id }) => id === current.id)
  if (
    held &&
    current &&
    current.since <= now &&
    (held.id === best.id ||
      (now - current.since < focusHoldMs && priority(best, approvals) >= 2))
  )
    return current
  return { id: best.id, since: now }
}

export function routePresentation(
  tasks: TaskRecord[],
  layer: TaskLayer,
  focusTaskId?: string,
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
  const terminal = tasks
    .filter((task) => terminalState(task.state))
    .sort(
      (a, b) =>
        (layer.motion.get(b.id)?.finishedAt ?? -Infinity) -
        (layer.motion.get(a.id)?.finishedAt ?? -Infinity),
    )[0]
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
    focusTaskId,
    transition,
  }
}

export function edgeModels(
  graph: TopologyGraph,
  layer: TaskLayer,
  selection: TopologySelection,
  focusId?: string,
): EdgeVisualModel[] {
  return [...graph.routes.values()].map((route) => {
    const tasks = route.taskIds.flatMap((id) => {
      const run = graph.runs.get(id)
      return run ? [run.task] : []
    })
    const related = route.taskIds.some((id) =>
      matchesSelection(graph, id, selection),
    )
    const emphasis =
      !selection || (selection.kind === 'filter' && related)
        ? 'normal'
        : related
          ? 'selected'
          : 'muted'
    const focusTaskId =
      focusId && route.taskIds.includes(focusId) ? focusId : undefined
    return {
      route,
      presentation: routePresentation(tasks, layer, focusTaskId),
      emphasis,
    }
  })
}
