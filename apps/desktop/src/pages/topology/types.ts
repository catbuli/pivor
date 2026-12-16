import type {
  AgentConfig,
  CliConfig,
  CliId,
  CliStatus,
  McpClientStatus,
  TaskRecord,
} from '@/bindings'

export type ParticipantKind = 'caller' | 'provider' | 'preset' | 'system'
export type ParticipantId = `${ParticipantKind}:${string}`
export type RunRelation = 'dispatch' | 'resume' | 'handoff' | 'context_summary'

export type Participant = {
  id: ParticipantId
  kind: ParticipantKind
  name?: string
  otherCount?: number
  cliId?: CliId
  parentId?: ParticipantId
  preset?: AgentConfig
  execution?: { config: CliConfig; status?: CliStatus; ready: boolean }
  mcp?: McpClientStatus
}

export type TopologyRun = {
  task: TaskRecord
  routeId: string
  callerId: ParticipantId
  handoffSourceId?: ParticipantId
}

export type TopologyRoute = {
  id: string
  sourceId: ParticipantId
  targetId: ParticipantId
  relation: RunRelation
  summaryFlow?: 'bypassed' | 'original'
  taskIds: string[]
}

export type TopologyGraph = {
  participants: Map<ParticipantId, Participant>
  routes: Map<string, TopologyRoute>
  runs: Map<string, TopologyRun>
}

export type TopologySelection =
  | { kind: 'participant'; id: ParticipantId }
  | { kind: 'route' | 'task'; id: string }
  | { kind: 'filter'; id: TaskFilter }
  | null

export type TaskFilter = 'running' | 'queued' | 'waiting' | 'all'
export type VisualPhase =
  'entering' | 'steady' | 'paused' | 'verifying' | 'finishing' | 'expired'
export type TerminalState = Extract<
  TaskRecord['state'],
  'succeeded' | 'failed' | 'interrupted' | 'cancelled'
>
export type RouteState =
  | 'running'
  | 'starting'
  | 'waiting'
  | 'queued'
  | 'cancelling'
  | 'verifying'
  | TerminalState

export type RouteTransitionKind =
  | 'dispatch'
  | 'dequeue'
  | 'handoff'
  | 'pause'
  | 'resumeStart'
  | 'unpause'
  | TerminalState

export type RouteTransition = {
  kind: RouteTransitionKind
  at: number
}

export type TaskMotion = {
  enteredAt?: number
  finishedAt?: number
  transition?: RouteTransition
}

export type TaskLayer = {
  records: TaskRecord[]
  motion: ReadonlyMap<string, TaskMotion>
  verifying: ReadonlySet<string>
}

export type RoutePresentation = {
  primaryState: RouteState
  runningCount: number
  waitingCount: number
  queuedCount: number
  cancellingCount: number
  activeTaskIds: string[]
  feedbackCount: number
  transition?: RouteTransition
}

export type NodeState =
  | 'approval'
  | 'waiting'
  | 'running'
  | 'cancelling'
  | 'queued'
  | 'verifying'
  | 'failed'
  | 'succeeded'
  | 'idle'

export type NodeVisualModel = {
  participant: Participant
  state: NodeState
  selected: boolean
}

export type EdgeVisualModel = {
  route: TopologyRoute
  presentation: RoutePresentation
  emphasis: 'selected' | 'normal' | 'muted'
}
