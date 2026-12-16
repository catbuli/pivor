import assert from 'node:assert/strict'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { PerspectiveCamera, Vector3 } from 'three'
import { register } from 'tsx/esm/api'

const loader = register({
  namespace: 'desktop-state',
  tsconfig: fileURLToPath(new URL('../tsconfig.json', import.meta.url)),
})
const load = (path) => loader.import(path, import.meta.url)
const { sessionRows } = await load('../src/lib/session-rows.ts')
const { commandExitCode, elapsed, inactivityDuration, taskTimeline } =
  await load('../src/lib/task-progress.ts')
const { dashboardAlerts, dismissAlert, readDismissedAlerts } = await load(
  '../src/lib/dashboard-alerts.ts',
)
const {
  handoffContext,
  handoffWorkspace,
  taskPermission,
  permissionChange,
  permissionSource,
  worktreeDetail,
} = await load('../src/lib/task-labels.ts')
const { setLocale, getLocale } = await load('../src/i18n/locale.ts')
const { mcpItemLabel, mcpDetail } = await load('../src/lib/mcp-labels.ts')
const { checkExecutable, scanExecutables } = await load(
  '../src/lib/executable-scan.ts',
)
const {
  cliAccountAuth,
  cliState,
  cliMcpState,
  cliNavigationState,
  canInstallMcp,
  detectedCliIds,
  executableCheckDetail,
  executableChoices,
  executableMode,
  executableOrigin,
  selectableExecutable,
  selectedExecutable,
} = await load('../src/lib/cli-labels.ts')
const { cliLoginError } = await load('../src/lib/cli-login-errors.ts')
const {
  callerParticipant,
  focusTask,
  matchesSelection,
  pendingApprovals,
  routePresentation,
  topologyCounts,
  topologyGraph,
} = await load('../src/pages/topology/model.ts')
const { cameraFov, fitParticipants, placeParticipants, viewDirection } =
  await load('../src/pages/topology/layout.ts')
const {
  confirmTaskResult,
  emptyObservations,
  markTaskDeparture,
  reconcileTaskList,
  taskLayer,
} = await load('../src/pages/topology/use-topology.ts')
const { demoEpoch, motionForTask } = await load(
  '../src/pages/topology/motion.ts',
)
const { demoTimeline } = await load('../src/pages/topology/demo.ts')
await loader.unregister()

test('account settings require the current CLI entry to report authorization', () => {
  const config = { id: 'zcode', executable: '/bin/zcode' }
  const official = { config, bundled_app: null, capabilities: {} }
  const bundled = {
    config,
    bundled_app: 'ZCode',
    capabilities: { account_auth: 'zcode_coding_plan' },
  }
  assert.equal(cliAccountAuth(config, official), null)
  assert.equal(cliAccountAuth(config, bundled), 'zcode_coding_plan')
  assert.equal(
    cliAccountAuth({ ...config, executable: '/another/zcode' }, bundled),
    null,
  )
  assert.equal(cliAccountAuth({ ...config, id: 'claude' }, bundled), null)
  assert.equal(cliAccountAuth(config, undefined), null)
})

const filters = { cli_id: null, cwd: null, query: null }
const task = {
  id: 'second',
  session_id: 'session',
  parent_task_id: 'first',
  state: 'running',
  cli_id: 'codex',
  prompt: 'Follow-up',
}
const session = { id: task.session_id, state: task.state }

test('topology distinguishes caller aliases, aggregated dispatches, handoff and later resumes', () => {
  const first = { ...task, id: 'first', caller: ' AGY ', parent_task_id: null }
  const duplicate = { ...first, id: 'parallel', caller: 'Antigravity' }
  const handoff = { source_cli_id: 'claude' }
  const handed = { ...first, id: 'handed', handoff }
  const resumed = { ...handed, id: 'resumed', parent_task_id: 'handed' }
  const cli = { id: 'codex', enabled: true }
  const graph = topologyGraph(
    [first, duplicate, handed, resumed],
    {
      settings: { clis: [cli] },
      clis: [{ config: cli, startup_verified: false }],
    },
    [{ id: 'codex', state: 'installed' }],
  )
  const routes = [...graph.routes.values()]
  assert.deepEqual(
    routes.map(({ relation, sourceId, taskIds }) => [
      relation,
      sourceId,
      taskIds,
    ]),
    [
      ['dispatch', 'caller:antigravity', ['first', 'parallel']],
      ['handoff', 'provider:claude', ['handed']],
      ['resume', 'provider:codex', ['resumed']],
    ],
  )
  assert.equal(graph.runs.get('resumed').callerId, 'caller:antigravity')
  assert.equal(graph.runs.get('resumed').handoffSourceId, 'provider:claude')
  const resumeGraph = topologyGraph([resumed], null, [])
  assert.equal(resumeGraph.participants.has('provider:claude'), false)
  assert.deepEqual(
    [...resumeGraph.routes.values()].map(({ sourceId, targetId, relation }) => [
      sourceId,
      targetId,
      relation,
    ]),
    [['provider:codex', 'provider:codex', 'resume']],
  )
  assert.equal(graph.participants.get('provider:codex').execution.ready, false)
  assert.equal(graph.participants.get('provider:codex').mcp.state, 'installed')
  assert.equal(graph.participants.get('caller:codex').mcp.state, 'installed')
  assert.equal(graph.participants.has('provider:antigravity'), false)
  assert.equal(callerParticipant('an unrelated codex tool').cliId, undefined)
  assert.equal(callerParticipant(' ').id, 'caller:unknown')
})

test('topology places enabled and referenced Agent presets around their bound CLI', () => {
  const agent = { id: 'review', cli_id: 'codex', name: 'Review', enabled: true }
  const disabled = { ...agent, id: 'inactive', enabled: false }
  const presets = Array.from({ length: 8 }, (_, index) => ({
    ...agent,
    id: `worker-${index}`,
  }))
  const run = { ...task, parent_task_id: null, agent_id: 'inactive' }
  const makeGraph = (records) =>
    topologyGraph(
      records,
      {
        settings: { agents: [agent, disabled, ...presets], clis: [] },
        clis: [],
      },
      [],
    )

  const idle = makeGraph([])
  assert.equal(idle.participants.has('provider:codex'), true)
  assert.equal(idle.participants.has('preset:inactive'), false)
  const graph = makeGraph([run])
  assert.equal(graph.participants.get('preset:review').preset, agent)
  assert.equal(
    graph.participants.get('preset:inactive').parentId,
    'provider:codex',
  )
  assert.equal(
    graph.routes.get(graph.runs.get(run.id).routeId).targetId,
    'preset:inactive',
  )
  assert.equal(
    matchesSelection(graph, run.id, {
      kind: 'participant',
      id: 'provider:codex',
    }),
    true,
  )

  const slots = placeParticipants([...graph.participants.values()])
  const parent = slots.get('provider:codex')
  const satellite = slots.get('preset:review')
  assert.equal(satellite.radius, parent.radius * 0.7)
  assert.ok(satellite.position.distanceTo(parent.position) < parent.radius * 3)
  for (const [id, placement] of slots) {
    if (!id.startsWith('preset:')) continue
    for (const [otherId, other] of slots) {
      if (id === otherId) continue
      assert.ok(
        placement.position.distanceTo(other.position) >
          placement.radius + other.radius,
      )
    }
  }
})

test('topology routes cross-Agent handoffs, Agent resumes, and CLI fallbacks', () => {
  const target = {
    id: 'reviewer',
    cli_id: 'codex',
    name: 'Reviewer',
    enabled: true,
  }
  const handoff = {
    source_cli_id: 'claude',
    source_agent_id: 'author',
    source_agent_name: 'Author',
  }
  const review = {
    ...task,
    id: 'review',
    parent_task_id: null,
    agent_id: target.id,
    handoff,
  }
  const resume = { ...review, id: 'resume', parent_task_id: review.id }
  const fallbacks = ['disabled', 'deleted', 'cli_changed'].map((reason) => ({
    ...resume,
    id: reason,
    agent_id: reason === 'deleted' ? 'removed' : target.id,
    agent_fallback_reason: reason,
  }))
  const direct = { ...review, id: 'direct', agent_id: undefined }
  const graph = topologyGraph(
    [review, resume, ...fallbacks, direct],
    { settings: { agents: [target], clis: [] }, clis: [] },
    [],
  )
  const routeFor = ({ id }) => {
    const { sourceId, targetId, relation } = graph.routes.get(
      graph.runs.get(id).routeId,
    )
    return [sourceId, targetId, relation]
  }
  assert.equal(graph.participants.get('preset:author').name, 'Author')
  assert.equal(
    graph.participants.get('preset:author').parentId,
    'provider:claude',
  )
  assert.equal(
    graph.participants.get('preset:removed').parentId,
    'provider:codex',
  )
  assert.deepEqual(routeFor(review), [
    'preset:author',
    'preset:reviewer',
    'handoff',
  ])
  assert.deepEqual(routeFor(resume), [
    'preset:reviewer',
    'preset:reviewer',
    'resume',
  ])
  assert.deepEqual(routeFor(direct), [
    'preset:author',
    'provider:codex',
    'handoff',
  ])
  for (const fallback of fallbacks)
    assert.deepEqual(routeFor(fallback), [
      'provider:codex',
      'provider:codex',
      'resume',
    ])
  assert.equal(
    matchesSelection(graph, review.id, {
      kind: 'participant',
      id: 'preset:author',
    }),
    true,
  )
})

test('topology fits the 3D node bounds around their center in wide and narrow viewports', () => {
  const nodes = [
    { position: new Vector3(-11, 1, -5), radius: 0.8 },
    { position: new Vector3(3, 4, 7), radius: 1.1 },
    { position: new Vector3(5, 2, -1), radius: 0.5 },
  ]
  const empty = fitParticipants([], 1200, 640)
  assert.deepEqual(empty.center.toArray(), [0, 0, 0])
  const wide = fitParticipants(nodes, 1200, 640)
  const narrow = fitParticipants(nodes, 390, 640, 58)
  assert.deepEqual(wide.center.toArray(), [-3, 2.5, 1])
  assert.ok(narrow.distance > wide.distance)

  for (const [width, height, bottomInset, fit] of [
    [1200, 640, 0, wide],
    [390, 640, 58, narrow],
  ]) {
    const camera = new PerspectiveCamera(cameraFov, width / height, 0.1, 500)
    camera.setViewOffset(width, height, 0, bottomInset / 2, width, height)
    camera.position
      .copy(fit.center)
      .addScaledVector(viewDirection, fit.distance)
    camera.lookAt(fit.center)
    camera.updateMatrixWorld()
    const target = fit.center.clone().project(camera)
    assert.ok(Math.abs(target.x) < 1e-10)
    assert.ok(Math.abs(target.y - bottomInset / height) < 1e-10)
    for (const { position, radius } of nodes) {
      for (const x of [-radius, radius]) {
        for (const z of [-radius, radius]) {
          const point = new Vector3(x, radius * 0.5, z)
            .add(position)
            .project(camera)
          const screenY = (height * (1 - point.y)) / 2
          assert.ok(Math.abs(point.x) < 1 - 24 / width)
          assert.ok(screenY > 12 && screenY < height - bottomInset - 12)
          assert.ok(Math.abs(point.z) < 1)
        }
      }
    }
  }
})

test('T11 topology verifies departures before giving terminal feedback', () => {
  const initial = reconcileTaskList(emptyObservations(), [task], 100, false)
  assert.deepEqual(initial.entries.get(task.id).motion, {})
  const missing = reconcileTaskList(initial, [], 200, true)
  assert.equal(missing.entries.get(task.id).task.state, 'running')
  const verifying = taskLayer(missing.entries, 200)
  assert.equal(verifying.verifying.has(task.id), true)
  assert.equal(routePresentation([task], verifying).primaryState, 'verifying')
  assert.equal(routePresentation([task], verifying).transition, undefined)
  assert.equal(confirmTaskResult(missing, task, 300), missing)
  for (const state of ['succeeded', 'failed', 'cancelled', 'interrupted']) {
    const confirmed = confirmTaskResult(missing, { ...task, state }, 400)
    assert.equal(confirmed.entries.get(task.id).task.state, state)
    assert.equal(confirmed.entries.get(task.id).motion.finishedAt, 400)
    assert.equal(
      reconcileTaskList(confirmed, [task], 500, true).entries.get(task.id).task
        .state,
      state,
    )
  }
  const newTask = { ...task, id: 'new' }
  assert.equal(
    reconcileTaskList(initial, [task, newTask], 200, true).entries.get(
      newTask.id,
    ).motion.enteredAt,
    200,
  )
})

const round = (number, fields = {}) => ({
  ...task,
  id: `round-${number}`,
  caller: 'Antigravity',
  created_at: new Date(number * 1000).toISOString(),
  updated_at: new Date(number * 1000).toISOString(),
  parent_task_id: null,
  ...fields,
})
const terminalRound = (task, state, at) => {
  const live = reconcileTaskList(emptyObservations(), [task], at - 50, false)
  return confirmTaskResult(
    markTaskDeparture(live, task.id),
    { ...task, state },
    at,
  )
}

test('T01 round 12 never replays the historical HTTP 429 from round 10', () => {
  const old = round(10, { state: 'failed', error: 'HTTP 429' })
  const latest = round(12, { parent_task_id: 'round-11' })
  const state = reconcileTaskList(
    emptyObservations(),
    [old, latest],
    12000,
    true,
  )
  assert.deepEqual(taskLayer(state.entries, 12000).records, [latest])
  assert.equal(confirmTaskResult(state, old, 12050), state)
  assert.equal(markTaskDeparture(state, old.id), state)
})

test('T02 newer round clears previous automatic failure immediately', () => {
  const previous = round(11)
  const failed = terminalRound(previous, 'failed', 11100)
  assert.equal(taskLayer(failed.entries, 11999).records[0].state, 'failed')
  const latest = round(12, { parent_task_id: previous.id })
  const updated = reconcileTaskList(failed, [latest], 12000, true)
  assert.deepEqual(taskLayer(updated.entries, 12000).records, [latest])
  assert.ok(updated.retired.has(previous.id))
})

test('T03 terminal feedback and observations expire at each state TTL', () => {
  for (const [state, ttl] of Object.entries({
    succeeded: 1450,
    failed: 4000,
    interrupted: 4000,
    cancelled: 650,
  })) {
    const finished = terminalRound(task, state, 1000)
    assert.equal(taskLayer(finished.entries, 999 + ttl).records.length, 1)
    assert.equal(taskLayer(finished.entries, 1000 + ttl).records.length, 0)
    const expired = reconcileTaskList(finished, [], 1000 + ttl, true)
    assert.equal(expired.entries.size, 0)
    assert.ok(expired.retired.has(task.id))
  }
})

const waiting = round(12, { state: 'waiting_input' })
const approval = {
  request_id: 'request',
  kind: 'file_change',
  expires_at: new Date(13000).toISOString(),
  detail: 'settings.png',
  decision: null,
}

test('T04 approval requires current matching detail, with a nonempty request and body', () => {
  for (const detail of [
    undefined,
    { ...waiting, approvals: [{ ...approval, detail: null }] },
    { ...waiting, approvals: [{ ...approval, detail: '    ' }] },
    { ...waiting, approvals: [{ ...approval, request_id: '' }] },
    { ...waiting, approvals: [{ ...approval, decision: 'deny' }] },
    {
      ...waiting,
      updated_at: new Date(10000).toISOString(),
      approvals: [approval],
    },
    { ...waiting, state: 'running', approvals: [approval] },
    { ...waiting, session_id: 'wrong', approvals: [approval] },
    { ...waiting, id: 'wrong', approvals: [approval] },
  ])
    assert.deepEqual(pendingApprovals(waiting, detail, 12400, true), [])
  assert.deepEqual(
    pendingApprovals(
      waiting,
      { ...waiting, approvals: [approval] },
      12400,
      false,
    ),
    [],
  )
})

test('T05 approval expiration is exclusive and the soonest expiry comes first', () => {
  const later = {
    ...approval,
    request_id: 'later',
    expires_at: new Date(15000).toISOString(),
  }
  const detail = {
    ...waiting,
    approvals: [later, { ...approval, expires_at: 'invalid' }, approval],
  }
  assert.deepEqual(pendingApprovals(waiting, detail, 12500, true), [
    approval,
    later,
  ])
  assert.deepEqual(pendingApprovals(waiting, detail, 13000, true), [later])
  assert.deepEqual(pendingApprovals(waiting, detail, 15000, true), [])
})

test('T07 mixed running, waiting and failed tasks share a running route', () => {
  const running = round(7)
  const failed = round(9, { state: 'failed', session_id: 'failed' })
  const records = [running, waiting, failed]
  const failureMotion = motionForTask(failed, running, {}, 12500, true)
  const presentation = routePresentation(records, {
    records,
    verifying: new Set(),
    motion: new Map([[failed.id, failureMotion]]),
  })
  assert.equal(presentation.primaryState, 'running')
  assert.deepEqual(presentation.activeTaskIds, [running.id, waiting.id])
  assert.equal(presentation.runningCount, 1)
  assert.equal(presentation.waitingCount, 1)
  assert.equal(presentation.transition.kind, 'failed')
})

test('T08 parallel dispatches aggregate active IDs and state counts by route', () => {
  const first = round(7, { session_id: 'other' })
  const records = [
    first,
    round(8),
    round(9, { state: 'queued' }),
    round(10, { state: 'cancelling' }),
  ]
  const graph = topologyGraph(records, null, [])
  assert.equal(graph.routes.size, 1)
  const view = routePresentation(records, {
    records,
    motion: new Map(),
    verifying: new Set(),
  })
  assert.equal(view.runningCount, 2)
  assert.equal(view.queuedCount, 1)
  assert.equal(view.cancellingCount, 1)
  assert.equal(view.activeTaskIds.length, 4)
})

test('T10 node focus excludes unrelated tasks and holds nonurgent focus for four seconds', () => {
  const first = round(1)
  const next = round(2, { cli_id: 'claude', session_id: 'second-session' })
  const layer = {
    records: [first, next],
    motion: new Map(),
    verifying: new Set(),
  }
  const graph = topologyGraph(layer.records, null, [])
  const held = { id: first.id, since: 500 }
  const select = (id) => ({ kind: 'participant', id })
  assert.equal(
    focusTask(
      graph,
      layer,
      select('provider:hermes'),
      500,
      new Set([next.id]),
      held,
    ),
    undefined,
  )
  assert.equal(
    focusTask(
      graph,
      layer,
      select('provider:codex'),
      500,
      new Set([next.id]),
      held,
    ).id,
    first.id,
  )
  assert.equal(focusTask(graph, layer, null, 4499, new Set(), held), held)
  assert.equal(focusTask(graph, layer, null, 4500, new Set(), held).id, next.id)
})

test('T12 repeated terminal and stale active updates cannot replay feedback', () => {
  const finished = terminalRound(task, 'failed', 1000)
  assert.equal(
    confirmTaskResult(finished, { ...task, state: 'failed' }, 1100),
    finished,
  )
  const expired = reconcileTaskList(finished, [task], 5000, true)
  assert.equal(expired.entries.size, 0)
  assert.equal(markTaskDeparture(expired, task.id), expired)
  assert.equal(
    confirmTaskResult(expired, { ...task, state: 'failed' }, 5100),
    expired,
  )
})

test('T13 resuming a handed-off round does not play handoff again', () => {
  const handoff = { source_cli_id: 'claude' }
  const handed = round(1, { handoff })
  const resumed = round(2, { handoff, parent_task_id: handed.id })
  assert.equal(
    motionForTask(handed, undefined, {}, 100, true).transition.kind,
    'handoff',
  )
  assert.equal(
    motionForTask(resumed, undefined, {}, 200, true).transition.kind,
    'dispatch',
  )
})

test('T16 rehearsal rebuilds deterministically and isolates real waiting counts', () => {
  const t = (key) => key
  const time = 8000
  const now = demoEpoch + time
  const timeline = demoTimeline(time, null, t)
  assert.deepEqual(demoTimeline(time, null, t), timeline)
  const sample = taskLayer(timeline, now)
  assert.deepEqual(
    topologyCounts([waiting, round(3)], sample, true, new Set(['demo-b'])),
    {
      counts: { running: 1, queued: 0, waiting: 1, all: 2, approvals: 1 },
      realWaiting: 1,
    },
  )
  assert.equal(demoTimeline(time, 7800, t).get('demo-b').task.state, 'running')
  assert.equal(
    demoTimeline(7799, 7800, t).get('demo-b').task.state,
    'waiting_input',
  )
  assert.equal(
    taskLayer(demoTimeline(18999, null, t), demoEpoch + 18999).records.some(
      ({ id }) => id === 'demo-d',
    ),
    true,
  )
  assert.equal(
    taskLayer(demoTimeline(19000, null, t), demoEpoch + 19000).records.some(
      ({ id }) => id === 'demo-d',
    ),
    false,
  )
  assert.equal(
    taskLayer(demoTimeline(22000, null, t), demoEpoch + 22000).records.length,
    0,
  )
})

test('timeline preserves descriptive titles and merges reported step fields', () => {
  const event = (sequence, step) => ({
    sequence,
    kind: 'item',
    text: '',
    occurred_at: `2026-12-14T00:00:0${sequence}Z`,
    steps: [step],
  })
  const first = event(1, {
    id: 'cmd',
    title: 'Call tool: Bash',
    state: 'running',
    kind: 'command',
    detail: 'rg needle src',
  })
  const failed = event(2, {
    id: 'cmd',
    title: 'Tool result',
    state: 'failed',
    exit_code: 1,
  })
  const sparse = event(3, { id: 'cmd', title: 'Tool result', state: 'failed' })
  const { timeline, omittedCount } = taskTimeline([first, failed, sparse])
  assert.equal(omittedCount, 0)
  assert.equal(timeline.length, 1)
  assert.deepEqual(timeline[0], {
    key: 'step:cmd',
    title: 'Call tool: Bash',
    state: 'failed',
    kind: 'command',
    detail: 'rg needle src',
    exit_code: 1,
    firstTime: first.occurred_at,
    lastTime: sparse.occurred_at,
    events: [first, failed, sparse],
  })
  assert.equal(commandExitCode(timeline[0]), 1)
  for (const fields of [
    { exit_code: 0 },
    { exit_code: undefined },
    { kind: 'mcp_tool' },
    { state: 'completed' },
  ]) {
    assert.equal(commandExitCode({ ...timeline[0], ...fields }), null)
  }

  const enriched = event(4, {
    id: 'cmd',
    title: 'cargo check',
    state: 'completed',
    kind: 'command',
    detail: 'Completed in workspace',
    exit_code: 0,
  })
  const retained = taskTimeline([sparse, enriched])
  assert.equal(retained.omittedCount, 2)
  assert.equal(retained.timeline[0].title, 'cargo check')
  assert.equal(retained.timeline[0].kind, 'command')
  assert.equal(retained.timeline[0].detail, 'Completed in workspace')
  assert.equal(retained.timeline[0].exit_code, 0)
  assert.deepEqual(taskTimeline([]), { timeline: [], omittedCount: 0 })
})

test('ZCode timeline hides historical streaming fragments and keeps tools and failures', () => {
  const event = (sequence, kind, steps = []) => ({
    sequence,
    kind,
    steps,
    text: '',
    occurred_at: null,
  })
  const events = [
    event(1, 'turn.started'),
    event(2, 'session.updated'),
    event(3, 'model.streaming'),
    event(4, 'model.streaming', [{ title: 'Response text', kind: 'message' }]),
    event(5, 'message.upserted', [
      { title: 'Message updated', kind: 'message' },
    ]),
    event(6, 'tool.updated', [
      { title: 'Call tool: Read', state: 'completed' },
    ]),
    event(7, 'model.streaming', [
      { title: 'Model stream error', state: 'failed' },
    ]),
    event(8, 'turn.failed'),
    event(9, 'result'),
  ]
  const { timeline, omittedCount } = taskTimeline(events, 'zcode')
  assert.deepEqual(
    timeline.map((step) => step.events[0].sequence),
    [1, 6, 7, 8],
  )
  assert.equal(omittedCount, 0)
  assert.equal(taskTimeline([events.at(-1)], 'zcode').timeline.length, 1)
})

test('CLI sign-in distinguishes service failures from authorization', (context) => {
  const previous = getLocale()
  context.after(() => setLocale(previous))
  setLocale('zh-CN')
  assert.match(
    cliLoginError({ code: 'cli_login_route_unavailable' }),
    /Pivor 后台.*任务结束.*服务与连接.*重启服务/,
  )
  assert.match(cliLoginError({ code: 'service_unavailable' }), /无法连接 Pivor/)
  assert.match(
    cliLoginError({ code: 'service_version_mismatch' }),
    /服务版本不同/,
  )
  assert.match(cliLoginError({ code: 'cli_login_failed' }), /检查授权/)
  assert.match(
    cliLoginError({ code: 'cli_login_model_update_failed' }),
    /已保存新账号授权.*更新默认模型未完成/,
  )
  assert.match(cliLoginError({ code: 'service_error' }), /应用日志/)
  assert.match(cliLoginError(new Error('Unexpected error')), /应用日志/)
  assert.match(cliLoginError({ code: 'config_changed' }), /可执行文件已变更/)
  assert.match(cliLoginError({ code: 'unsupported_capability' }), /此 CLI/)
  const invalid = { code: 'cli_login_invalid_response' }
  assert.match(cliLoginError(invalid), /账号状态/)
  assert.match(
    cliLoginError(invalid, 'zcode.loginInvalid'),
    /未确认所选个人套餐/,
  )
  setLocale('en')
  assert.match(
    cliLoginError({ code: 'cli_login_route_unavailable' }),
    /restart the service/,
  )
  assert.match(cliLoginError({ code: 'cli_login_timeout' }), /timed out/)
})

test('inactivity labels preserve exact intervals in both languages', (context) => {
  const previous = getLocale()
  context.after(() => setLocale(previous))
  setLocale('zh-CN')
  assert.deepEqual([90, 300, 3600].map(inactivityDuration), [
    '90 秒',
    '5 分钟',
    '1 小时',
  ])
  setLocale('en')
  assert.deepEqual([90, 300, 3600].map(inactivityDuration), [
    '90s',
    '5 min',
    '1 hr',
  ])
})

test('permission labels follow the selected turn and never infer missing history', (context) => {
  const previous = getLocale()
  context.after(() => setLocale(previous))
  setLocale('zh-CN')
  assert.equal(taskPermission(), '未记录')
  assert.equal(permissionSource(task), '未记录')
  const writable = { ...task, permission: 'allow_edits' }
  assert.equal(permissionChange(writable), null)
  const changed = {
    ...writable,
    permission_context: {
      source: 'settings',
      previous_permission: 'read_only',
    },
  }
  assert.match(permissionChange(changed), /上轮只读.*CLI 配置.*原目录/)
  assert.equal(permissionChange({ ...changed, permission: 'read_only' }), null)
  setLocale('en')
  assert.match(
    permissionChange({ ...changed, worktree_path: '/repo' }),
    /Managed worktree/,
  )
  assert.equal(
    permissionSource({ permission_context: { source: 'handoff_default' } }),
    'Read-only handoff default',
  )
  assert.equal(
    permissionSource({ permission_context: { source: 'request' } }),
    'Explicit request',
  )
  assert.equal(
    permissionSource({ permission_context: { source: 'agent' } }),
    'Agent preset',
  )
  assert.equal(
    permissionSource({ permission_context: { source: 'resume_fallback' } }),
    'Resume fallback',
  )
})

test('the dashboard prioritizes unconfirmed stops and expires failures after 24 hours', () => {
  const now = Date.parse('2026-01-02T12:00:00Z')
  const day = 24 * 60 * 60 * 1000
  const failure = (id, age) => ({
    id,
    session_id: id,
    state: 'failed',
    updated_at: new Date(now - age).toISOString(),
  })
  const latest = failure('latest', 1000)
  const older = failure('older', day - 1)
  const pending = {
    ...failure('pending', day * 2),
    state: 'interrupted',
    stop_unconfirmed: true,
  }
  const cleanup = { ...failure('cleanup', day), stop_unconfirmed: true }
  const recent = [
    older,
    { ...failure('restart', 100), state: 'interrupted' },
    latest,
    failure('expired', day),
    pending,
    cleanup,
  ]
  assert.deepEqual(dashboardAlerts(recent, [], [], now), [
    cleanup,
    pending,
    latest,
    older,
  ])
  assert.deepEqual(dashboardAlerts(recent, [], [], now + day), [
    cleanup,
    pending,
  ])
})

test('only the newest turn can raise a reminder, even after dismissal or a resume', () => {
  const now = Date.parse('2026-01-02T12:00:00Z')
  const latest = {
    ...task,
    state: 'failed',
    updated_at: new Date(now).toISOString(),
  }
  const previous = { ...latest, id: 'first', stop_unconfirmed: true }
  const recent = [latest, previous]
  assert.deepEqual(dashboardAlerts(recent, [], ['first'], now), [latest])
  assert.deepEqual(dashboardAlerts(recent, [], ['second'], now), [])
  assert.deepEqual(
    dashboardAlerts(recent, [{ ...task, id: 'third' }], [], now),
    [],
  )
  for (const state of ['succeeded', 'running', 'queued', 'cancelled']) {
    assert.deepEqual(
      dashboardAlerts([{ ...latest, state }, previous], [], [], now),
      [],
    )
  }
})

test('dashboard dismissals keep a bounded local list and handle invalid or unavailable storage', (t) => {
  const saved = Object.getOwnPropertyDescriptor(globalThis, 'localStorage')
  t.after(() => {
    if (saved) Object.defineProperty(globalThis, 'localStorage', saved)
    else delete globalThis.localStorage
  })
  let data = '{'
  Object.defineProperty(globalThis, 'localStorage', {
    configurable: true,
    value: {
      getItem: () => data,
      setItem: (_, value) => {
        data = value
      },
    },
  })
  assert.deepEqual(readDismissedAlerts(), [])
  data = '[null, 4, "previous"]'
  assert.deepEqual(dismissAlert('failed'), ['previous', 'failed'])
  assert.deepEqual(readDismissedAlerts(), ['previous', 'failed'])
  dismissAlert(
    'latest',
    Array.from({ length: 100 }, (_, i) => String(i)),
  )
  assert.equal(readDismissedAlerts().length, 100)
  assert.equal(readDismissedAlerts().at(-1), 'latest')
  assert.equal(readDismissedAlerts().includes('0'), false)
  delete globalThis.localStorage
  assert.deepEqual(dismissAlert('pending'), ['pending'])
})

test('the queue timer uses the time of submission until execution starts', () => {
  const created_at = '2026-01-01T00:00:00Z'
  const now = Date.parse(created_at) + 36000
  const queued = { ...task, state: 'queued', created_at, queue_position: 2 }
  const locale = getLocale()
  try {
    setLocale('zh-CN')
    assert.deepEqual(elapsed(queued, now), {
      label: '36 秒',
      description: '排队第 2 位 · 已等待 36 秒',
    })
    const running = {
      ...queued,
      state: 'running',
      started_at: '2026-01-01T00:00:30Z',
    }
    assert.deepEqual(elapsed(running, now), {
      label: '6 秒',
      description: '已运行 6 秒',
    })
  } finally {
    setLocale(locale)
  }
})

test('a resumed task matches the initial prompt, never its follow-up', () => {
  const details = [{ session, tasks: [{ prompt_preview: 'Initial prompt' }] }]
  const search = (query, data = details) =>
    sessionRows([task], [], data, { ...filters, query }, null).activeRows
  assert.deepEqual(search('INITIAL'), [task])
  assert.deepEqual(search('Follow-up'), [])
  assert.deepEqual(search('Follow-up', []), [])
})

test('active tasks and notification targets do not duplicate history or bypass filters', () => {
  const past = { id: 'past', state: 'succeeded' }
  const navigation = { id: 'other', state: 'failed' }
  const rows = (target, search = filters) =>
    sessionRows([task], [session, past], [], search, target).historyRows
  assert.deepEqual(rows(past), [past])
  assert.deepEqual(rows(navigation), [navigation, past])
  assert.deepEqual(rows(navigation, { ...filters, query: 'initial' }), [past])
})

test('finished tasks without an end timestamp do not show a running clock', () => {
  const started = { ...task, started_at: '2026-01-01T00:00:00Z' }
  const now = Date.parse(started.started_at) + 5000
  assert.ok(elapsed(started, now).label)
  assert.equal(elapsed({ ...started, state: 'failed' }, now).label, null)
})

test('handoff labels reflect the selected first-turn context and current permissions', (context) => {
  const previous = getLocale()
  context.after(() => setLocale(previous))
  setLocale('zh-CN')
  const source = {
    source_task_id: 'source-id',
    source_session_id: 'source-session',
    include_prompt: false,
    include_output: false,
    include_changes: false,
  }
  assert.equal(handoffContext(source), '首轮未选择共享来源内容')
  const selected = { ...source, include_output: true, include_changes: true }
  const zh = handoffContext(selected)
  assert.match(zh, /原任务状态/)
  assert.match(zh, /原任务输出/)
  assert.match(zh, /Git 基线与变更文件名/)
  assert.doesNotMatch(zh, /原指令|source-id|source-session/)
  assert.doesNotMatch(
    handoffContext({ ...source, include_changes: true }),
    /原任务状态/,
  )
  assert.equal(
    handoffWorkspace({ ...source, workspace: 'source' }),
    '来源任务目录',
  )
  assert.equal(
    handoffWorkspace({ ...source, workspace: 'original' }),
    '原始目录',
  )
  assert.equal(
    handoffWorkspace({
      ...source,
      workspace: 'source',
      worktree_owner_session_id: 'other-session',
    }),
    '共用 Worktree',
  )
  assert.equal(taskPermission('read_only'), '只读')
  assert.equal(taskPermission('allow_edits'), '允许修改')
  setLocale('en')
  assert.match(
    handoffContext({ ...source, include_prompt: true }),
    /source prompt/,
  )
  assert.doesNotMatch(handoffContext(selected), /source prompt/)
  assert.equal(taskPermission('read_only'), 'Read only')
})

test('shared worktree messages distinguish the owner and active tasks', (context) => {
  const previous = getLocale()
  context.after(() => setLocale(previous))
  setLocale('zh-CN')
  const busy = 'Wait for all tasks using this worktree to finish'
  const owner = 'Only the original session can clean up this shared worktree'
  assert.match(worktreeDetail(busy), /所有使用此 Worktree 的任务/)
  assert.match(worktreeDetail(owner), /创建此 Worktree 的会话/)
  assert.equal(worktreeDetail('Git error'), 'Git error')
  setLocale('en')
  assert.equal(worktreeDetail(busy), busy)
})

test('a newly enabled CLI is pending until the saved configuration is checked', () => {
  const config = { executable: 'hermes', enabled: false }
  const enabled = { ...config, enabled: true }
  const status = {
    config,
    resolved_path: '/bin/hermes',
    startup_verified: false,
  }
  assert.equal(cliState(enabled, status).tone, 'muted')
  assert.equal(cliState(enabled, { ...status, config: enabled }).tone, 'danger')
})

test('compact CLI labels never hide a path change or failed startup', () => {
  const config = { executable: 'codex', enabled: true }
  const status = { config, resolved_path: '/bin/codex', startup_verified: true }
  assert.ok(cliState(config, status).shortLabel)
  assert.equal(
    cliState({ ...config, executable: '/other' }, status).shortLabel,
    undefined,
  )
  assert.equal(
    cliState(config, { ...status, startup_verified: false }).shortLabel,
    undefined,
  )
})

test('an unchecked or broken MCP connection retains the full status', () => {
  const client = { state: 'installed', tracks_client: true, items: [] }
  assert.ok(cliMcpState(client).shortLabel)
  assert.equal(cliMcpState().shortLabel, undefined)
  assert.equal(
    cliMcpState({ ...client, diagnostics: { protocol: { passed: false } } })
      .shortLabel,
    undefined,
  )
  assert.equal(
    cliMcpState({ ...client, tracks_client: false }).shortLabel,
    undefined,
  )
})

test('only scanned targets allow installation and replacement stays independent', () => {
  const client = {
    detected: true,
    config_path: '/home/demo/.codex/config.toml',
    revision: 'r1',
    state: 'ready',
    locations: { target_source: 'default', review_reason: 'different_roots' },
  }
  assert.equal(canInstallMcp(client), true)
  for (const patch of [
    { detected: false },
    { locations: undefined },
    { locations: { target_source: 'invalid' } },
    { config_path: '' },
    { revision: '' },
    { state: 'invalid' },
    { state: 'missing' },
  ]) {
    assert.equal(canInstallMcp({ ...client, ...patch }, true), false)
  }
  const otherCommand = { ...client, state: 'different_command' }
  assert.equal(canInstallMcp(otherCommand), false)
  assert.equal(canInstallMcp(otherCommand, true), true)
  assert.equal(cliMcpState(otherCommand).tone, 'warning')
  const conflict = { ...client, state: 'conflict' }
  assert.equal(canInstallMcp(conflict), false)
  assert.equal(canInstallMcp(conflict, true), true)
  const installed = {
    ...client,
    state: 'installed',
    tracks_client: true,
    items: [],
  }
  assert.equal(cliMcpState(installed).tone, 'success')
  assert.equal(canInstallMcp(installed), false)
  assert.equal(canInstallMcp({ ...installed, tracks_client: false }), true)
})

test('a configuration alone remains distinct from a runnable CLI', () => {
  const client = {
    id: 'codex',
    detected: true,
    executable: null,
    state: 'ready',
    items: [],
  }
  const config = { id: 'codex', executable: '/removed', enabled: true }
  const status = { config, resolved_path: null, startup_verified: false }
  assert.deepEqual(detectedCliIds([status], [client]), [])
  assert.notEqual(
    cliNavigationState(config, status, client).label,
    cliState(config, status).label,
  )
  assert.deepEqual(
    detectedCliIds([], [{ ...client, executable: '/bin/codex' }]),
    ['codex'],
  )
})

test('candidate labels require service metadata and preserve independent sources', () => {
  for (const path of ['/bin/codex', '/Applications/Unknown.app/MacOS/codex']) {
    assert.equal(executableOrigin({ path }), '')
  }
  const candidate = {
    version: '0.1.2-rc.7',
    discovered_via: 'shell_path',
    bundled_app: 'ChatGPT',
  }
  const label = executableOrigin(candidate)
  assert.ok(
    label.includes(candidate.version) &&
      label.includes('PATH') &&
      label.includes('ChatGPT'),
  )
})

test('the default follows discovery order while a pinned path keeps its own position and source', () => {
  const first = {
    path: '/node/bin/dsh',
    version: '0.2.2-rc.5',
    discovered_via: 'shell_path',
    startup_verified: true,
  }
  const shim = { ...first, path: '/shims/dsh' }
  const scan = {
    resolved_path: first.path,
    preferred_path: first.path,
    candidates: [first, shim],
    truncated: false,
  }
  const original = executableChoices(scan)
  assert.equal(original.preferred, first)
  assert.deepEqual(original.available, [first, shim])
  assert.equal(selectedExecutable('deepseek', 'dsh', original), first)
  assert.equal(selectedExecutable('deepseek', first.path, original), first)
  const reordered = executableChoices({
    ...scan,
    preferred_path: shim.path,
    candidates: [shim, first],
  })
  assert.deepEqual(reordered.available, [shim, first])
  assert.equal(selectedExecutable('deepseek', 'dsh', reordered), shim)
  assert.equal(selectedExecutable('deepseek', first.path, reordered), first)
  assert.notEqual(
    executableMode('deepseek', first.path),
    executableMode('deepseek', 'dsh'),
  )
  assert.notEqual(
    executableMode('deepseek', first.path),
    executableMode('deepseek', 'my-dsh'),
  )
})

test('custom paths remain selectable after the default choices, including at the result limit', () => {
  const custom = { path: '/custom/codex', startup_verified: true }
  const paths = Array.from({ length: 16 }, (_, index) => ({
    path: '/bin/' + index + '/codex',
    startup_verified: true,
  }))
  const choices = executableChoices({
    resolved_path: custom.path,
    preferred_path: paths[0].path,
    candidates: [...paths.slice(0, 15), custom],
    truncated: true,
  })
  assert.equal(choices.truncated, true)
  assert.equal(choices.preferred, paths[0])
  assert.deepEqual(choices.available, [...paths.slice(0, 15), custom])
  assert.equal(selectedExecutable('codex', custom.path, choices), custom)
  assert.equal(selectedExecutable('codex', 'my-codex', choices), undefined)
})

test('failed or missing choices never select another available path silently', () => {
  const broken = {
    path: '/node/bin/dsh',
    startup_verified: false,
    detail: 'Exit code 1',
  }
  const shim = { path: '/shims/dsh', startup_verified: true }
  const scan = {
    resolved_path: broken.path,
    preferred_path: broken.path,
    candidates: [broken, shim],
    truncated: false,
  }
  const choices = executableChoices(scan)
  assert.equal(choices.preferred, broken)
  assert.deepEqual(choices.available, [shim])
  assert.deepEqual(choices.unavailable, [broken])
  assert.equal(selectedExecutable('deepseek', 'dsh', choices), undefined)
  assert.equal(selectedExecutable('deepseek', broken.path, choices), undefined)
  assert.equal(selectedExecutable('deepseek', shim.path, choices), shim)
  const missing = executableChoices({
    ...scan,
    preferred_path: shim.path,
    resolved_path: null,
    candidates: [shim],
  })
  assert.equal(missing.preferred, shim)
  assert.equal(selectedExecutable('deepseek', broken.path, missing), undefined)
  const empty = executableChoices({
    ...scan,
    resolved_path: null,
    candidates: [],
  })
  assert.equal(empty.preferred, undefined)
  assert.equal(selectedExecutable('deepseek', 'dsh', empty), undefined)
})

test('one scan publishes a pinned path while a slower default is still checking', async () => {
  const slow = {
    path: '/bin/hermes',
    startup_checking: true,
    startup_verified: false,
  }
  const fast = {
    ...slow,
    path: '/opt/hermes',
    discovered_via: 'shell_path',
    bundled_app: 'Hermes',
  }
  const gate = Promise.withResolvers()
  const calls = []
  const snapshots = []
  const discover = async (request) => {
    calls.push([request.mode, request.executable])
    if (request.mode === 'list')
      return {
        resolved_path: fast.path,
        preferred_path: slow.path,
        candidates: [slow, fast],
      }
    if (request.executable === slow.path) await gate.promise
    return {
      resolved_path: request.executable,
      candidates: [
        {
          path: request.executable,
          startup_verified: true,
          version: request.executable === slow.path ? '1.0.0' : '2.0.0',
          discovered_via: 'explicit_path',
        },
      ],
    }
  }
  const scanning = scanExecutables(
    'hermes',
    fast.path,
    () => true,
    (scan) => snapshots.push(executableChoices(scan)),
    discover,
  )
  await new Promise((resolve) => setImmediate(resolve))
  assert.deepEqual(calls, [
    ['list', fast.path],
    ['check', slow.path],
    ['check', fast.path],
  ])
  assert.equal(snapshots.length, 2)
  assert.equal(snapshots[0].unavailable.length, 0)
  assert.equal(selectedExecutable('hermes', fast.path, snapshots[0]), fast)
  assert.equal(selectableExecutable(fast), false)
  const partial = snapshots[1]
  assert.equal(partial.preferred.startup_checking, true)
  const ready = selectedExecutable('hermes', fast.path, partial)
  assert.equal(ready.version, '2.0.0')
  assert.equal(ready.discovered_via, 'shell_path')
  assert.equal(ready.bundled_app, 'Hermes')
  assert.equal(selectableExecutable(ready), true)
  gate.resolve()
  await scanning
  assert.deepEqual(
    snapshots[2].available.map((item) => item.version),
    ['1.0.0', '2.0.0'],
  )
  assert.equal(selectedExecutable('hermes', fast.path, snapshots[2]), ready)
})

test('closing or replacing a scan discards stale checks and stops requesting queued paths', async () => {
  const gate = Promise.withResolvers()
  const candidates = Array.from({ length: 8 }, (_, i) => ({
    path: '/bin/' + i,
    startup_checking: true,
  }))
  const checks = []
  const results = []
  let current = true
  const scanning = scanExecutables(
    'codex',
    'codex',
    () => current,
    (value) => results.push(value),
    async (request) => {
      if (request.mode === 'list')
        return { candidates, resolved_path: candidates[0].path }
      checks.push(request.executable)
      await gate.promise
      return { candidates: [], resolved_path: null }
    },
  )
  await new Promise((resolve) => setImmediate(resolve))
  assert.equal(checks.length, 4)
  current = false
  gate.resolve()
  await scanning
  assert.equal(checks.length, 4)
  assert.equal(results.length, 1)
})

test('custom paths use exactly one check and never fall back to another path', async () => {
  const calls = []
  const result = await checkExecutable(
    'hermes',
    '/missing',
    async (request) => {
      calls.push(request)
      return {
        resolved_path: null,
        candidates: [{ path: '/bin/hermes', startup_verified: true }],
      }
    },
  )
  assert.equal(result, undefined)
  assert.deepEqual(calls, [
    { cli_id: 'hermes', executable: '/missing', mode: 'check' },
  ])
})

test('a running version check stays neutral until the CLI exits', (context) => {
  const previous = getLocale()
  context.after(() => setLocale(previous))
  setLocale('zh-CN')
  const config = { id: 'hermes', enabled: true, executable: 'hermes' }
  const status = {
    config,
    resolved_path: '/bin/hermes',
    available: true,
    startup_checking: true,
    startup_verified: false,
    startup_timeout_secs: null,
  }
  assert.deepEqual(cliState(config, status), {
    label: '正在检查版本…',
    tone: 'muted',
  })
  assert.equal(
    cliState({ ...config, enabled: false }, status).shortLabel,
    '未启用',
  )
  const done = { ...status, startup_checking: false }
  assert.equal(
    cliState(config, { ...done, startup_verified: true }).tone,
    'success',
  )
  assert.equal(cliState(config, { ...done, available: false }).tone, 'danger')
})

test('a version timeout reports the actual limit and keeps the selected path', (context) => {
  const previous = getLocale()
  context.after(() => setLocale(previous))
  setLocale('zh-CN')
  const first = {
    path: '/shims/hermes',
    startup_verified: false,
    startup_timeout_secs: 30,
    detail: 'CLI version check timed out after 30 seconds',
  }
  const other = { ...first, path: '/bin/hermes' }
  const broken = {
    ...first,
    path: '/broken/hermes',
    startup_timeout_secs: null,
    detail: 'Exit code 127',
  }
  const choices = executableChoices({
    candidates: [first, other, broken],
    resolved_path: first.path,
    preferred_path: first.path,
    truncated: false,
  })
  assert.deepEqual(choices.available, [first, other])
  assert.deepEqual(choices.unavailable, [broken])
  assert.equal(selectedExecutable('hermes', 'hermes', choices), first)
  assert.equal(selectedExecutable('hermes', other.path, choices), other)
  assert.equal(selectableExecutable(first), true)
  assert.equal(selectableExecutable(broken), false)
  const config = { id: 'hermes', enabled: true, executable: other.path }
  const status = {
    ...other,
    config,
    available: true,
    resolved_path: other.path,
  }
  assert.deepEqual(cliState(config, status), {
    label: '版本检查超时（30 秒）',
    tone: 'warning',
  })
  assert.equal(cliState({ ...config, enabled: false }, status).tone, 'muted')
  const recovered = {
    ...other,
    startup_verified: true,
    startup_timeout_secs: null,
    version: '0.23.6',
  }
  const rescanned = executableChoices({
    candidates: [first, recovered],
    resolved_path: first.path,
    preferred_path: first.path,
    truncated: false,
  })
  assert.equal(selectedExecutable('hermes', 'hermes', rescanned), first)
  assert.equal(selectedExecutable('hermes', other.path, rescanned), recovered)
  assert.equal(executableOrigin(recovered), '0.23.6')
  assert.equal(cliState(config, { ...status, ...recovered }).tone, 'success')
})

test('older services keep their timeout diagnostics without advertising unsupported task execution', (context) => {
  const previous = getLocale()
  context.after(() => setLocale(previous))
  setLocale('zh-CN')
  const detail =
    'CLI command timed out after 5 seconds. Check the executable in a terminal'
  const first = { path: '/shims/hermes', startup_verified: false, detail }
  const second = { ...first, path: '/bin/hermes' }
  const scan = {
    candidates: [first, second],
    resolved_path: first.path,
    truncated: false,
  }
  const choices = executableChoices(scan)
  assert.deepEqual(choices.unavailable, [first, second])
  assert.deepEqual(choices.available, [])
  assert.equal(selectedExecutable('hermes', 'hermes', choices), undefined)
  assert.equal(executableCheckDetail(detail), '版本检查超时（5 秒）')
  assert.equal(
    executableCheckDetail('CLI startup check failed: ' + detail),
    executableCheckDetail(detail),
  )
  const other = { ...second, detail: 'Unexpected output from /bin/hermes' }
  assert.equal(executableCheckDetail(other.detail), other.detail)
  assert.equal(
    executableCheckDetail(
      'CLI failed (exit code 1). Error output: ' + other.detail,
    ),
    '版本检查失败（退出码 1） ' + other.detail,
  )
  setLocale('en')
  assert.match(executableCheckDetail(detail), /timed out after 5 seconds/)
})

test('MCP diagnostics localize known messages without dropping paths, errors, or unknown details', (context) => {
  const previous = getLocale()
  context.after(() => setLocale(previous))
  setLocale('zh-CN')
  const message =
    'The pivor MCP entry matches the current configuration and includes a client identifier'
  const web =
    'Harness Web profile @deepseek-ai/dsh-mcp-client plugin entry and pivor configuration: ' +
    message
  const shared =
    'The pivor MCP entry in the shared file matches. Update the connection to install it in the native configuration. The native configuration update preserves the servers in the shared file /Users/test user/.agents/mcp.json and leaves that file intact'
  const agentChecks = [
    [
      'Initialization, discovery of 12 tools, cli_list and agent_list passed',
      '初始化成功，已发现 12 个工具，cli_list 和 agent_list 查询通过。',
    ],
    [
      'agent_list query failed: access denied',
      'agent_list 查询失败。access denied',
    ],
    [
      'agent_list did not return valid agents with unique IDs and supported CLIs',
      'agent_list 未返回 ID 唯一且绑定受支持 CLI 的有效 Agent 列表。',
    ],
  ]
  assert.equal(mcpItemLabel('codex', { id: 'plugin_skill' }), '委派技能')
  assert.equal(mcpItemLabel('deepseek', { id: 'mcp_config' }), 'MCP 插件配置')
  assert.equal(
    mcpItemLabel('codex', { id: 'future', label: 'New check' }),
    'New check',
  )
  assert.match(mcpDetail(message), /客户端标识/)
  assert.match(mcpDetail(web), /@deepseek-ai\/dsh-mcp-client.*客户端标识/)
  assert.match(
    mcpDetail(shared),
    /共享文件.*\/Users\/test user\/.agents\/mcp.json.*不变/,
  )
  assert.match(
    mcpDetail(
      'Initialization, discovery of 12 tools, and the cli_list query passed',
    ),
    /12 个工具.*cli_list/,
  )
  assert.match(
    mcpDetail('MCP initialization failed: access denied'),
    /初始化失败.*access denied/,
  )
  for (const [detail, localized] of agentChecks)
    assert.equal(mcpDetail(detail), localized)
  assert.equal(
    mcpDetail('Unexpected backend detail'),
    'Unexpected backend detail',
  )
  setLocale('en')
  assert.equal(mcpDetail(message), message)
  assert.equal(mcpDetail(shared), shared)
  assert.equal(mcpDetail(web), web)
  for (const [detail] of agentChecks) assert.equal(mcpDetail(detail), detail)
})
