import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { api, type Snapshot } from '@/api'
import type {
  CliId,
  McpClientStatus,
  TaskApproval,
  TaskRecord,
} from '@/bindings'
import { useI18n } from '@/i18n'
import type { TaskTarget } from '@/lib/dashboard-alerts'
import { hasLiveElapsed } from '@/lib/task-progress'
import { nextSecond, useNow } from '@/lib/use-now'
import { Button } from '@/ui/components/button'
import { TopologyCanvas } from './canvas'
import { demoTimeline, useDemoTopology } from './demo'
import { DemoPlayback, TopologyHud } from './hud'
import { TopologyInspector } from './inspector'
import {
  focusTask,
  pendingApprovals,
  topologyCounts,
  topologyGraph,
  type Focus,
} from './model'
import { demoEpoch, terminalState } from './motion'
import type { TopologySelection } from './types'
import { taskLayer, useLiveTopology, useTopologyDetails } from './use-topology'
import './topology.css'

const approvalKey = (id: string, request: string) =>
  JSON.stringify([id, request])

export function TopologyPage({
  snapshot,
  clients,
  tasks,
  taskError,
  retryTasks,
  offline,
  onOpenTask,
  onSelectCli,
  onOpenAgents,
}: {
  snapshot: Snapshot | null
  clients: McpClientStatus[]
  tasks: TaskRecord[] | null
  taskError: string
  retryTasks: () => void
  offline: boolean
  onOpenTask: (target: TaskTarget) => void
  onSelectCli: (id: CliId) => void
  onOpenAgents: () => void
}) {
  const { t } = useI18n()
  const [selection, setSelection] = useState<TopologySelection>(null)
  const [demo, setDemo] = useState(false)
  const [dismissed, setDismissed] = useState<ReadonlySet<string>>(new Set())
  const [heldFocus, setHeldFocus] = useState<Focus>()
  const [retainedTask, setRetainedTask] = useState<TaskRecord>()
  const resetView = useRef<(() => void) | null>(null)
  const { observations, confirm, forget } = useLiveTopology(
    tasks,
    snapshot?.health.instance_id,
  )
  const playback = useDemoTopology(demo)
  const demoRuns = demo
    ? demoTimeline(playback.time, playback.approvedAt, t)
    : null
  const now = demo ? demoEpoch + playback.time : Date.now()
  const layer = taskLayer(demoRuns ?? observations.entries, now)
  const graph = topologyGraph(
    layer.records,
    demo ? null : snapshot,
    demo ? [] : clients,
    demo ? ['Antigravity', 'Codex'] : [],
  )
  const freshList = !offline && !taskError && tasks !== null
  const selectedId = selection?.kind === 'task' ? selection.id : undefined
  const observedTask = selectedId
    ? (demoRuns ?? observations.entries).get(selectedId)?.task
    : undefined
  const detailIds = new Set<string>()
  if (!demo) {
    for (const id of layer.verifying) detailIds.add(id)
    for (const task of layer.records) {
      if (
        !terminalState(task.state) &&
        (task.state === 'waiting_input' ||
          task.id === selectedId ||
          task.id === heldFocus?.id)
      )
        detailIds.add(task.id)
    }
  }
  const { details, retry } = useTopologyDetails(
    detailIds,
    layer.verifying,
    demo ? undefined : selectedId,
    confirm,
    forget,
  )
  const selectedDetail =
    !demo && selectedId ? details.get(selectedId) : undefined
  const selectedTask =
    observedTask ??
    (!demo && selectedId && retainedTask?.id === selectedId
      ? retainedTask
      : undefined)
  const approvals = new Map<string, TaskApproval[]>()

  function detailFor(task: TaskRecord) {
    if (demo) return task
    const detail = details.get(task.id)?.task
    if (
      detail?.session_id === task.session_id &&
      detail.state === task.state &&
      Date.parse(detail.updated_at) >= Date.parse(task.updated_at)
    )
      return detail
    return task
  }

  for (const task of layer.records) {
    const detail = details.get(task.id)
    const valid = pendingApprovals(
      task,
      demo ? task : detail?.task,
      now,
      demo || (freshList && !detail?.error && !layer.verifying.has(task.id)),
    )
    if (valid.length) approvals.set(task.id, valid)
  }
  const approvalIds = new Set(approvals.keys())
  const priorityApprovals = new Set(
    [...approvals]
      .filter(([id, entries]) =>
        entries.some(
          ({ request_id }) => !dismissed.has(approvalKey(id, request_id)),
        ),
      )
      .map(([id]) => id),
  )
  const focus = focusTask(
    graph,
    layer,
    selection,
    now,
    priorityApprovals,
    playback.scrubbing && demo ? undefined : heldFocus,
  )
  const focusedTask = focus ? graph.runs.get(focus.id)?.task : undefined
  const focusedApproval =
    focusedTask &&
    approvals
      .get(focusedTask.id)
      ?.find(
        ({ request_id }) =>
          !dismissed.has(approvalKey(focusedTask.id, request_id)),
      )
  const approvalExpiry = Math.min(
    Infinity,
    ...[...approvals.values()].map(([first]) => Date.parse(first.expires_at)),
  )
  const tick = useCallback(
    (clock: number) =>
      Math.min(
        nextSecond(clock),
        approvalExpiry > clock ? approvalExpiry : Infinity,
      ),
    [approvalExpiry],
  )
  const needsClock =
    !!(focusedTask && hasLiveElapsed(focusedTask)) ||
    !!(
      selectedTask &&
      !layer.verifying.has(selectedTask.id) &&
      hasLiveElapsed(selectedTask)
    ) ||
    approvals.size > 0
  useNow(!demo && needsClock ? tick : null)

  useLayoutEffect(() => {
    if (observedTask && !demo) setRetainedTask(observedTask)
  }, [observedTask, demo])

  useLayoutEffect(() => {
    setHeldFocus(focus)
  }, [focus?.id, focus?.since])

  const select = useCallback(
    (next: TopologySelection) =>
      setSelection((current) =>
        current?.kind === next?.kind && current?.id === next?.id ? null : next,
      ),
    [],
  )

  useEffect(() => {
    const escape = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !event.defaultPrevented) setSelection(null)
    }
    window.addEventListener('keydown', escape)
    return () => window.removeEventListener('keydown', escape)
  }, [])

  const liveTasks = (tasks ?? []).filter(
    ({ id }) =>
      !observations.entries.get(id)?.verifying && !observations.retired.has(id),
  )
  const { counts, realWaiting } = topologyCounts(
    liveTasks,
    layer,
    demo,
    approvalIds,
  )
  const approvalContext = useRef({ demo, freshList, layer, details })
  useLayoutEffect(() => {
    approvalContext.current = { demo, freshList, layer, details }
  })

  function changeDemo(enabled: boolean) {
    setSelection(null)
    setRetainedTask(undefined)
    setHeldFocus(undefined)
    setDemo(enabled)
    if (enabled) playback.replay()
  }

  function dismissApproval(taskId: string, requestId: string) {
    setDismissed((previous) =>
      new Set(previous).add(approvalKey(taskId, requestId)),
    )
  }

  async function openApproval(task: TaskRecord, approval: TaskApproval) {
    if (demo) {
      if (
        pendingApprovals(task, task, now, true).some(
          ({ request_id }) => request_id === approval.request_id,
        )
      )
        playback.approve()
      return
    }
    const valid = (detail?: TaskRecord) => {
      const context = approvalContext.current
      const latest = context.layer.records.find(({ id }) => id === task.id)
      const queried = context.details.get(task.id)
      return (
        !!latest &&
        pendingApprovals(
          latest,
          detail ?? queried?.task,
          Date.now(),
          !context.demo &&
            context.freshList &&
            !queried?.error &&
            !context.layer.verifying.has(task.id),
        ).some(({ request_id }) => request_id === approval.request_id)
      )
    }
    if (!valid()) return
    try {
      const detail = await api.task(task.id)
      if (valid(detail))
        onOpenTask({ id: task.id, session_id: task.session_id })
      else retry(task.id)
    } catch {
      retry(task.id)
    }
  }

  const inspected =
    selection &&
    ((selection.kind === 'task' && selectedTask) ||
      (selection.kind === 'participant' &&
        graph.participants.has(selection.id)) ||
      (selection.kind === 'route' && graph.routes.has(selection.id)) ||
      selection.kind === 'filter')
      ? selection
      : null

  return (
    <section className="topology-page">
      <TopologyHud
        counts={demo || tasks ? counts : null}
        stale={!demo && (!!taskError || offline)}
        demo={demo}
        realWaiting={realWaiting}
        filter={selection?.kind === 'filter' ? selection.id : undefined}
        onFilter={(id) => select({ kind: 'filter', id })}
        onDemoChange={changeDemo}
        onReset={() => resetView.current?.()}
      />
      {!demo && taskError && (
        <div className="topology-task-error" role="status">
          <span>{t('topology.listError', { error: taskError })}</span>
          <Button preset="secondary" size="xs" onClick={retryTasks}>
            {t('common.retry')}
          </Button>
        </div>
      )}
      <div className="topology-workspace" data-demo={demo}>
        <TopologyCanvas
          graph={graph}
          layer={layer}
          selection={inspected}
          now={now}
          demo={demo}
          demoClock={demo ? playback.clock : undefined}
          scrubbing={demo && playback.scrubbing}
          focus={focusedTask}
          detail={focusedTask && detailFor(focusedTask)}
          approval={focusedApproval}
          select={select}
          resetRef={resetView}
          onApproval={openApproval}
          onDismissApproval={dismissApproval}
        />
        {inspected && (
          <TopologyInspector
            key={`${inspected.kind}:${inspected.id}`}
            graph={graph}
            layer={layer}
            selection={inspected}
            task={selectedTask && detailFor(selectedTask)}
            detailError={selectedDetail?.error}
            approvals={approvals}
            now={now}
            demo={demo}
            select={select}
            onOpenTask={onOpenTask}
            onSelectCli={onSelectCli}
            onOpenAgents={onOpenAgents}
            onApproval={openApproval}
            onRetry={() => {
              if (selectedId) retry(selectedId)
            }}
          />
        )}
        {demo && (
          <DemoPlayback
            playback={{
              ...playback,
              seek: (value) => {
                setHeldFocus(undefined)
                playback.seek(value)
              },
              replay: () => changeDemo(true),
            }}
          />
        )}
      </div>
    </section>
  )
}
