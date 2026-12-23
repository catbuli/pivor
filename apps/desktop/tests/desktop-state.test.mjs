import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { Group, PerspectiveCamera, Raycaster, Vector3 } from 'three'
import { OrbitControls } from 'three/addons/controls/OrbitControls.js'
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
  approvalSandbox,
  approvalStatus,
  handoffContext,
  handoffWorkspace,
  isTaskActive,
  taskPermission,
  permissionChange,
  permissionSource,
  summaryStatusLabel,
  taskProgressLabel,
  taskPolicyRows,
  worktreeDetail,
} = await load('../src/lib/task-labels.ts')
const { eventRefreshDelay } = await load('../src/lib/task-updates.ts')
const { setLocale, getLocale, translate } = await load('../src/i18n/locale.ts')
const { I18nProvider } = await load('../src/i18n/provider.tsx')
const { ToastProvider } = await load('../src/lib/use-toast.tsx')
const { TooltipProvider } = await load('../src/ui/components/tooltip.tsx')
const { antigravityDomainsError, hasApprovalModes, normalizeCliPermissions } =
  await load('../src/lib/cli-permissions.ts')
const { ApprovalModeSetting } = await load('../src/pages/cli/approval-mode.tsx')
const { CliPage } = await load('../src/pages/cli/page.tsx')
const { SandboxSettings } = await load('../src/pages/cli/sandbox-settings.tsx')
const { mcpItemLabel, mcpDetail } = await load('../src/lib/mcp-labels.ts')
const { checkExecutable, scanExecutables } = await load(
  '../src/lib/executable-scan.ts',
)
const {
  approvalChannel,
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
  createModelCatalogCache,
  effortUnsupported,
  fetchModelCatalog,
  fetchModelEfforts,
  isLegacyBareModel,
  mergeModelCatalog,
  modelCatalogKey,
  modelCatalogTtlMs,
  modelChangeEffort,
  reasoningEffortOptions,
  routedModelLabel,
  selectCatalogModel,
  settlePendingEffort,
} = await load('../src/lib/model-selection.ts')
const {
  callerParticipant,
  executionStates,
  executionTarget,
  focusedChain,
  focusIndex,
  focusQueue,
  relationForTask,
  visibleParticipants,
  matchesSelection,
  pendingApprovals,
  routePresentation,
  topologyCounts,
  topologyGraph,
  turnFocusPage,
} = await load('../src/pages/topology/model.ts')
const { layoutLabels } = await load('../src/pages/topology/labels.ts')
const {
  advanceOrbit,
  agentOutline,
  clipPath,
  laneOffset,
  orbitAxes,
  pathOffset,
  presetOrbitStart,
  projectedOutline,
  cameraFov,
  fitParticipants,
  inspectorPanTarget,
  orbitPoint,
  placeParticipants,
  presetOrbitPeriod,
  routeCurve,
  routeDetourWeight,
  viewDirection,
} = await load('../src/pages/topology/layout.ts')
const { ParticipantLogo } = await load('../src/pages/topology/inspector.tsx')
const { PresetIcon } = await load('../src/pages/topology/preset-icon.tsx')
const { RouteVisual } = await load('../src/pages/topology/route-visual.ts')
const { TopologyScene } = await load('../src/pages/topology/scene.ts')
const {
  confirmTaskResult,
  emptyObservations,
  findSessionTurn,
  markTaskDeparture,
  reconcileTaskList,
  taskLayer,
  withSummarySnapshots,
} = await load('../src/pages/topology/use-topology.ts')
const { demoEpoch, motionForTask, transitionProgress } = await load(
  '../src/pages/topology/motion.ts',
)
const { demoAgents, demoTimeline } = await load('../src/pages/topology/demo.ts')
const { palettes } = await load('../src/pages/topology/palette.ts')
await loader.unregister()

test('task state fixture matches desktop activity and generated bindings', async () => {
  const read = (path) => readFile(new URL(path, import.meta.url), 'utf8')
  const [fixture, bindings] = await Promise.all([
    read('../../../crates/core/tests/fixtures/task-states.json'),
    read('../src/bindings.ts'),
  ])
  const rows = JSON.parse(fixture)
  const declaration = bindings.match(
    /^export type TaskState =([\s\S]*?)(?=^export |$(?![\s\S]))/m,
  )
  assert.ok(declaration)
  const variants = declaration[1]
    .trim()
    .replace(/^\|/, '')
    .split('|')
    .map((token) => {
      const variant = token.trim().match(/^'([a-z_]+)'$/)
      assert.ok(variant, token)
      return variant[1]
    })
  assert.equal(new Set(rows.map(({ state }) => state)).size, rows.length)
  assert.deepEqual(variants.sort(), rows.map(({ state }) => state).sort())
  for (const { state, active } of rows) {
    assert.equal(isTaskActive(state), active, state)
  }
})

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
      ['resume', 'caller:antigravity', ['resumed']],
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
    [['caller:antigravity', 'provider:codex', 'resume']],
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

  const { placements, orbits } = placeParticipants([
    ...graph.participants.values(),
  ])
  const parent = placements.get('provider:codex')
  const orbit = orbits.get('provider:codex')
  assert.equal(orbits.size, 1)
  assert.equal(orbit.members.length, 10)
  for (const id of orbit.members) assert.ok(placements.get(id).radius > 0)
  for (const limit of [5, 8, 10]) {
    const { visible, collapsed } = visibleParticipants(
      graph,
      limit,
      new Set(),
      null,
    )
    assert.equal(visible.filter(({ kind }) => kind === 'preset').length, limit)
    assert.ok(visible.some(({ id }) => id === 'preset:inactive'))
    assert.equal(collapsed.get('provider:codex') ?? 0, 10 - limit)
  }
  const expanded = visibleParticipants(
    graph,
    5,
    new Set(['provider:codex']),
    null,
  )
  assert.equal(
    expanded.visible.filter(({ kind }) => kind === 'preset').length,
    10,
  )
})

test('topology orbits ease into a pause and resume from the same phase', () => {
  const motion = { angle: 0, speed: 1 }
  for (let elapsed = 0; elapsed < presetOrbitPeriod / 4; elapsed += 16)
    assert.equal(
      advanceOrbit(motion, Math.min(16, presetOrbitPeriod / 4 - elapsed), false),
      true,
    )
  assert.ok(Math.abs(motion.angle - Math.PI / 2) < 1e-10)
  assert.equal(advanceOrbit(motion, 16, true), true)
  assert.ok(motion.speed > 0 && motion.speed < 1)
  for (let frame = 0; frame < 30; frame++) advanceOrbit(motion, 16, true)
  const stopped = motion.angle
  assert.equal(advanceOrbit(motion, 16, true), false)
  assert.equal(motion.angle, stopped)
  assert.equal(advanceOrbit(motion, 600, false), true)
  assert.equal(motion.angle, stopped)
  assert.equal(motion.speed, 0)
  advanceOrbit(motion, 240, false)
  assert.equal(motion.speed, 0.5)
  assert.ok(motion.angle > stopped)
  advanceOrbit(motion, 240, false)
  assert.equal(motion.speed, 1)

  const briefHover = { angle: 0, speed: 1 }
  advanceOrbit(briefHover, 60, true)
  advanceOrbit(briefHover, 180, false)
  assert.equal(briefHover.speed, 0)
  const phaseAfterBraking = briefHover.angle
  advanceOrbit(briefHover, 600, false)
  assert.equal(briefHover.angle, phaseAfterBraking)
  assert.equal(briefHover.speed, 0)
})

test('topology keeps Agent groups orbiting during tasks, handoffs and camera drags', () => {
  const parent = 'provider:codex'
  const agent = 'preset:worker'
  const orbit = { angle: 0, speed: 1, members: [agent] }
  const nodes = [
    { participant: { id: parent, kind: 'provider' }, selected: true },
    { participant: { id: agent, kind: 'preset' }, state: 'running' },
  ]
  const scene = {
    input: {
      nodes,
      edges: [
        {
          route: {
            sourceId: 'caller:codex',
            targetId: agent,
            relation: 'dispatch',
          },
        },
        {
          route: {
            sourceId: agent,
            targetId: 'preset:reviewer',
            relation: 'handoff',
          },
        },
      ],
    },
    orbits: new Map([[parent, orbit]]),
    interacting: true,
    focused: parent,
    reduced: { matches: false },
    placeOrbitMembers(id, projectedOrbit, radius) {
      assert.equal(id, parent)
      assert.equal(projectedOrbit, orbit)
      assert.equal(radius, 30)
    },
  }
  const radii = new Map([[parent, 30]])
  const advance = (elapsed, playing = true) =>
    TopologyScene.prototype.advanceOrbits.call(scene, elapsed, playing, radii)
  assert.equal(advance(1000), true)
  assert.ok(Math.abs(orbit.angle - Math.PI / 18) < 1e-12)
  assert.equal(scene.projectRoutes, true)

  for (const hold of [
    () => {
      scene.hovered = parent
    },
    () => {
      scene.hovered = agent
    },
    () => {
      scene.focused = agent
    },
    () => {
      nodes[1].selected = true
    },
    () => {
      scene.input.scrubbing = true
    },
  ]) {
    hold()
    advance(240)
    assert.equal(orbit.speed, 0)
    const stopped = orbit.angle
    assert.equal(advance(1000), false)
    assert.equal(orbit.angle, stopped)
    scene.hovered = undefined
    scene.focused = undefined
    nodes[1].selected = false
    scene.input.scrubbing = false
    advance(600)
    assert.equal(orbit.angle, stopped)
    assert.equal(advance(480), true)
    assert.ok(orbit.angle > stopped)
  }

  advance(240, false)
  const paused = orbit.angle
  assert.equal(advance(300, false), false)
  assert.equal(orbit.angle, paused)
  scene.reduced.matches = true
  assert.equal(advance(2000), false)
  assert.equal(orbit.angle, paused)
})

test('topology clamps screen-space pan around the graph and resets smoothly', () => {
  const camera = new PerspectiveCamera(cameraFov, 900 / 600)
  camera.position.copy(viewDirection).multiplyScalar(18)
  const controls = new OrbitControls(camera)
  controls.domElement = { clientHeight: 600 }
  controls.enableDamping = true
  const placements = new Map([
    ['caller:claude', { position: new Vector3(-2, 0, 4), radius: 1 }],
    ['provider:codex', { position: new Vector3(6, 0, 0), radius: 1 }],
  ])
  const scene = {
    controls,
    camera,
    width: 900,
    height: 600,
    bottomInset: 0,
    placements,
    orbits: new Map(),
    reduced: { matches: false },
    cameraChanged() {},
  }
  const fit = (reset) => TopologyScene.prototype.fitCamera.call(scene, reset)
  fit()
  const center = new Vector3(2, 0, 2)
  assert.ok(controls.cursor.equals(center))
  assert.ok(controls.target.equals(center))
  const offset = camera.position.clone().sub(center)
  controls.pan(60, 30)
  assert.ok(controls.target.distanceTo(center) < 1)
  assert.ok(controls.target.y > 0)
  for (let frame = 0; frame < 8; frame++) controls.pan(500, 500)
  assert.ok(Math.abs(controls.target.distanceTo(center) - 9) < 1e-12)
  assert.ok(
    camera.position.clone().sub(controls.target).distanceTo(offset) < 1e-12,
  )
  const dragged = controls.target.clone()
  scene.cameraAdjusted = true
  fit()
  assert.ok(controls.target.equals(dragged))

  fit(true)
  assert.ok(controls.target.distanceTo(dragged) < 1e-12)
  const start = scene.cameraMotion.startedAt
  const advanceReset = (time) => {
    const moving = TopologyScene.prototype.advanceCameraMotion.call(scene, time)
    controls.update()
    return moving
  }
  assert.equal(advanceReset(start + 180), true)
  assert.ok(Math.abs(controls.target.distanceTo(center) - 4.5) < 1e-12)
  assert.equal(advanceReset(start + 360), true)
  assert.equal(advanceReset(start + 376), false)
  assert.ok(controls.target.distanceTo(center) < 1e-12)
  assert.ok(camera.position.clone().sub(center).distanceTo(offset) < 1e-12)

  controls.pan(60, 30)
  assert.ok(controls.target.distanceTo(center) > 0)
  scene.reduced.matches = true
  fit(true)
  assert.ok(controls.target.equals(center))
  assert.equal(scene.cameraMotion, undefined)
})

test('topology inspector avoidance clears both route endpoints with bounded screen-space pan', () => {
  const camera = new PerspectiveCamera(cameraFov, 1.5)
  camera.position.set(4, 7, 15)
  camera.lookAt(0, 0, 0)
  camera.setViewOffset(900, 600, 0, 28, 900, 600)
  camera.updateMatrixWorld()
  const viewport = { width: 900, height: 600 }
  const panel = { left: 620, top: 20, bottom: 545 }
  const anchor = (x, y, z, halfWidth) => ({
    position: new Vector3(x / 450 - 1, 1 - y / 300, z).unproject(camera),
    halfWidth,
    halfHeight: 20,
  })
  const safe = anchor(450, 300, 0.98, 25)
  const below = anchor(715, 575, 0.98, 25)
  const nearby = anchor(705, 300, 0.965, 25)
  const farther = anchor(690, 300, 0.988, 45)
  const origin = new Vector3()
  const pan = (points, target = origin, radius = 9) =>
    inspectorPanTarget(camera, viewport, panel, points, target, origin, radius)
  assert.equal(pan([safe, below]), undefined)
  const right = new Vector3().setFromMatrixColumn(camera.matrixWorld, 0)
  const bounded = pan([farther], right.clone().multiplyScalar(8.5))
  assert.ok(Math.abs(bounded.length() - 9) < 1e-10)
  assert.equal(pan([farther], right.clone().multiplyScalar(9)), undefined)

  const target = pan([nearby, farther])
  const offset = camera.position.clone()
  camera.position.add(target)
  camera.lookAt(target)
  camera.updateMatrixWorld()
  assert.ok(camera.position.clone().sub(target).distanceTo(offset) < 1e-12)
  const edges = [nearby, farther].map(({ position, halfWidth }) => {
    const p = position.clone().project(camera)
    assert.ok(Math.abs((1 - p.y) * 300 - 300) < 1e-10)
    return (p.x + 1) * 450 + halfWidth
  })
  assert.ok(Math.abs(Math.max(...edges) - (panel.left - 24)) < 1e-10)
})

test('topology focuses real endpoints, same-session rounds and handoff chains without widening through shared lanes', () => {
  const tasks = [
    { id: 'first', caller: 'Codex', agent_id: 'worker', session_id: 'original' },
    { id: 'next', caller: 'Antigravity', agent_id: 'worker', session_id: 'original', parent_task_id: 'first' },
    {
      id: 'review',
      caller: 'Codex',
      cli_id: 'claude',
      agent_id: 'reviewer',
      session_id: 'review-session',
      handoff: {
        source_task_id: 'unlisted-original-round',
        source_session_id: 'original',
        source_cli_id: 'codex',
        source_agent_id: 'worker',
      },
    },
    { id: 'review-next', caller: 'DeepSeek', cli_id: 'claude', agent_id: 'reviewer', session_id: 'review-session', parent_task_id: 'review' },
    { id: 'shared-lane', caller: 'Codex', agent_id: 'worker', session_id: 'parallel' },
    { id: 'parallel-next', caller: 'ZCode', agent_id: 'worker', session_id: 'parallel', parent_task_id: 'shared-lane' },
    { id: 'unrelated', caller: 'Hermes', cli_id: 'hermes', session_id: 'outside' },
  ].map((record) => ({
    ...task,
    cli_id: 'codex',
    handoff: null,
    parent_task_id: null,
    ...record,
  }))
  const graph = topologyGraph(tasks, null, [], ['Idle Caller'])
  const route = (id) => graph.runs.get(id).routeId
  const chain = (kind, id, active = true) => focusedChain(graph, { kind, id }, active)
  const selectedTask = chain('task', 'next')
  assert.deepEqual(selectedTask.routes, new Set(
    ['first', 'next', 'review', 'review-next'].map(route),
  ))
  assert.deepEqual(chain('task', 'review-next').routes, selectedTask.routes)
  assert.deepEqual(selectedTask.participants, new Set([
    'caller:antigravity',
    'caller:codex',
    'caller:deepseek',
    'preset:worker',
    'preset:reviewer',
    'provider:codex',
    'provider:claude',
  ]))
  assert.equal(route('first'), route('shared-lane'))
  assert.ok(chain('route', route('first')).routes.has(route('parallel-next')))
  assert.ok(chain('participant', 'provider:codex').routes.has(route('review')))
  assert.ok(chain('participant', 'caller:deepseek').routes.has(route('first')))
  assert.equal(selectedTask.routes.has(route('parallel-next')), false)
  assert.equal(selectedTask.routes.has(route('unrelated')), false)
  assert.equal(chain('participant', 'caller:custom:idle caller', false), undefined)
  assert.equal(focusedChain(graph, null, true), undefined)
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
  assert.equal(graph.participants.has('preset:removed'), false)
  assert.deepEqual(routeFor(review), [
    'preset:author',
    'preset:reviewer',
    'handoff',
  ])
  assert.deepEqual(routeFor(resume), [
    'caller:unknown',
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
      'caller:unknown',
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
  for (const [run, id] of [
    [resume, 'preset:author'],
    [fallbacks[0], 'preset:reviewer'],
  ])
    assert.equal(
      matchesSelection(graph, run.id, { kind: 'participant', id }),
      false,
    )
  const rebound = topologyGraph(
    [resume],
    null,
    [],
    [],
    [{ ...target, cli_id: 'claude' }],
  )
  const historical = rebound.participants.get('preset:reviewer@codex')
  assert.equal(historical.parentId, 'provider:codex')
  assert.equal(
    rebound.participants.get('preset:reviewer').parentId,
    'provider:claude',
  )
  assert.equal(
    matchesSelection(rebound, resume.id, {
      kind: 'participant',
      id: 'preset:reviewer',
    }),
    false,
  )
  assert.equal(relationForTask(resume), 'resume')
  assert.equal(executionTarget(fallbacks[0]), 'provider:codex')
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
  const narrow = fitParticipants(
    nodes,
    390,
    640,
    58,
    new Map([[nodes[2], { x: 78, y: 84 }]]),
  )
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

test('context summary state labels and task refreshes distinguish the queued target from the system task', () => {
  setLocale('en')
  assert.equal(
    taskProgressLabel({ state: 'queued', queue_wait_reason: 'context_summary' }),
    'Summarizing context',
  )
  assert.equal(
    taskProgressLabel({ state: 'queued', handoff: { summary_status: 'pending' } }),
    'Summarizing context',
  )
  assert.equal(summaryStatusLabel('fallback', 'cancelled'), 'Used original context · Summary cancelled')
  const event = { kind: 'context_summary', task_id: 'summary', state: 'cancelled', sequence: null }
  assert.equal(eventRefreshDelay({ kind: 'standard' }, event), null)
  assert.equal(eventRefreshDelay({ kind: 'context_summary' }, event), 200)
  const target = { ...event, kind: 'standard', task_id: 'target', state: 'queued', summary_status: 'fallback' }
  assert.equal(eventRefreshDelay({ taskId: 'target' }, target), 200)
  assert.equal(eventRefreshDelay({ kind: 'standard' }, { ...target, kind: undefined }), 200)
  assert.equal(eventRefreshDelay({ kind: 'standard' }, { ...target, sequence: 1 }), null)
})

test('topology retains a linked summary snapshot, renders the bypass, and avoids repeated summary edges on resume', () => {
  const source = round(1, { cli_id: 'codex', state: 'succeeded', session_id: 'source' })
  const summary = round(2, {
    kind: 'context_summary',
    cli_id: 'claude',
    state: 'succeeded',
    session_id: 'summary',
    summary_origin: { source_task_id: source.id, target_task_id: 'round-3' },
  })
  const target = round(3, {
    cli_id: 'zcode',
    session_id: 'target',
    handoff: {
      source_task_id: source.id,
      source_session_id: source.session_id,
      source_cli_id: source.cli_id,
      summary_task_id: summary.id,
      summary_status: 'summarized',
    },
  })
  const snapshots = new Map([[summary.id, { task: summary }]])
  const base = { records: [source, target], motion: new Map(), verifying: new Set() }
  const layer = withSummarySnapshots(base, snapshots)
  const graph = topologyGraph(layer.records, null, [])
  const systemId = 'system:context_summary:claude'
  assert.equal(graph.participants.get(systemId).kind, 'system')
  assert.ok(placeParticipants([...graph.participants.values()]).placements.has(systemId))
  const inbound = graph.routes.get(graph.runs.get(summary.id).routeId)
  const outbound = graph.routes.get(graph.runs.get(target.id).routeId)
  assert.deepEqual(
    [inbound, outbound].map(({ sourceId, targetId, relation }) => [sourceId, targetId, relation]),
    [
      ['provider:codex', systemId, 'context_summary'],
      [systemId, 'provider:zcode', 'context_summary'],
    ],
  )
  const chain = focusedChain(graph, { kind: 'task', id: target.id }, true)
  assert.ok(chain.routes.has(inbound.id) && chain.routes.has(outbound.id))

  const failed = { ...summary, state: 'cancelled' }
  const fallback = { ...target, handoff: { ...target.handoff, summary_status: 'fallback' } }
  const bypass = topologyGraph([source, fallback, failed], null, [])
  const route = bypass.routes.get(bypass.runs.get(target.id).routeId)
  assert.deepEqual([route.sourceId, route.targetId, route.relation, route.summaryFlow], ['provider:codex', 'provider:zcode', 'handoff', 'original'])
  const bypassed = bypass.routes.get(bypass.runs.get(summary.id).routeId)
  assert.equal(bypassed.summaryFlow, 'bypassed')
  assert.equal(executionStates(bypass, layer, new Set()).has(systemId), false)
  assert.ok(focusedChain(bypass, { kind: 'task', id: summary.id }, true).routes.has(route.id))

  const resume = round(4, { ...target, id: 'round-4', parent_task_id: target.id })
  const continued = withSummarySnapshots({ ...base, records: [resume] }, snapshots)
  const resumed = topologyGraph(continued.records, null, [])
  assert.equal(continued.records.length, 1)
  assert.deepEqual([...resumed.routes.values()].map(({ relation }) => relation), ['resume'])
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
  assert.equal(presentation.feedbackCount, 1)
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
  assert.equal(view.feedbackCount, 0)
})

test('route presentation separates retained results from active and verifying tasks', () => {
  const failed = round(1, { state: 'failed' })
  const succeeded = round(2, { state: 'succeeded' })
  const unconfirmed = round(3)
  const records = [failed, succeeded, unconfirmed]
  const layer = { records, verifying: new Set([unconfirmed.id]), motion: new Map() }
  const finished = routePresentation([failed, succeeded], layer)
  assert.deepEqual(finished.activeTaskIds, [])
  assert.equal(finished.feedbackCount, 2)
  assert.equal(finished.primaryState, 'failed')
  const mixed = routePresentation(records, layer)
  assert.deepEqual(mixed.activeTaskIds, [])
  assert.equal(mixed.feedbackCount, 2)
  assert.equal(mixed.primaryState, 'verifying')
  const verifying = routePresentation([unconfirmed], layer)
  assert.deepEqual(verifying.activeTaskIds, [])
  assert.equal(verifying.feedbackCount, 0)
})

test('T10 focus queue sorts by approval, state, creation time and ID', () => {
  const first = round(1)
  const next = round(2)
  const tie = { ...next, id: 'round-2-z' }
  const failed = round(3, { state: 'failed' })
  const success = round(4, { state: 'succeeded' })
  const verifying = round(5)
  const layer = {
    records: [first, tie, success, failed, next, verifying, waiting],
    motion: new Map(),
    verifying: new Set([verifying.id]),
  }
  assert.deepEqual(focusQueue(layer, new Set([waiting.id])), [
    waiting, failed, next, tie, first, success,
  ])
  const finished = terminalRound(first, 'failed', 1000)
  assert.equal(focusQueue(taskLayer(finished.entries, 4999), new Set()).length, 1)
  assert.deepEqual(focusQueue(taskLayer(finished.entries, 5000), new Set()), [])
})

test('T10 focus paging follows the selected canvas route or participant and wraps by task ID', () => {
  const first = round(1, { agent_id: 'worker', agent_name: 'Worker' })
  const next = round(2, {
    cli_id: 'claude',
    session_id: 'second-session',
    parent_task_id: 'previous',
  })
  const latest = round(3, { caller: 'Claude Desktop' })
  const layer = {
    records: [first, next, latest],
    motion: new Map(),
    verifying: new Set(),
  }
  const queue = focusQueue(layer, new Set())
  const graph = topologyGraph(layer.records, null, [])
  const worker = { kind: 'participant', id: 'preset:worker' }
  const route = { kind: 'route', id: graph.runs.get(next.id).routeId }
  assert.equal(focusIndex(queue, graph, null), 0)
  assert.equal(focusIndex(queue, graph, worker), 2)
  assert.equal(focusIndex(queue, graph, route), 1)
  assert.equal(focusIndex(queue, graph, { kind: 'task', id: first.id }), 2)
  assert.equal(focusIndex(queue, graph, worker, next.id), 1)
  assert.equal(focusIndex([next, latest, first], graph, worker, next.id), 0)
  assert.equal(focusIndex([latest, first], graph, worker, next.id), 1)
  assert.equal(turnFocusPage(queue, 0, -1), first.id)
  assert.equal(turnFocusPage(queue, 2, 1), latest.id)
  assert.equal(turnFocusPage(queue, 1, 1), first.id)
  assert.equal(turnFocusPage([], 0, 1), undefined)
})

test('T10 route badges keep their anchor and sibling offset as projections intersect', () => {
  const makeLabel = (id, height = 20, keyboardOnly = false) => ({
    dataset: { topologyAnchor: id },
    offsetWidth: 60,
    offsetHeight: height,
    style: {},
    classList: { contains: (name) => keyboardOnly && name === 'topology-route-keyboard' },
  })
  const dispatch = makeLabel('dispatch-a')
  const sibling = makeLabel('dispatch-b')
  const tall = makeLabel('dispatch-c', 28)
  const fourth = makeLabel('dispatch-d')
  const added = makeLabel('dispatch-0')
  const keyboard = makeLabel('dispatch-keyboard', 20, true)
  const resume = makeLabel('resume')
  const handoff = makeLabel('handoff')
  const icon = makeLabel('icon:caller:test')
  const stage = {
    clientWidth: 720,
    clientHeight: 480,
    querySelectorAll(selector) {
      assert.equal(selector, '[data-topology-anchor]')
      return [dispatch, sibling, tall, fourth, added, keyboard, resume, handoff, icon]
    },
  }
  const calls = []
  let x = 420
  const routeFor = ({ dataset }) => {
      const id = dataset.topologyAnchor
      const relation = id.startsWith('dispatch') ? 'dispatch' : id
      return [id, {
        model: { route: { sourceId: 'caller:test', relation } },
        anchor(fraction, offset) {
          calls.push([id, fraction, offset])
          return { point: { x, y: 200 + offset, visible: true } }
        },
      }]
  }
  const routes = new Map(
    [dispatch, sibling, tall, fourth, keyboard, resume, handoff].map(routeFor),
  )
  const slots = new Map()
  layoutLabels(stage, [], routes, 50, slots)
  const expected = [
    ['dispatch-a', 0.3, 22],
    ['dispatch-b', 0.3, 22],
    ['dispatch-c', 0.3, 22],
    ['dispatch-d', 0.3, 22],
    ['dispatch-keyboard', 0.3, 22],
    ['resume', 0.53, -20],
    ['handoff', 0.68, 16],
  ]
  assert.deepEqual(calls.splice(0), expected)
  assert.equal(resume.style.transform, 'translate3d(390.00px, 170.00px, 0)')
  assert.equal(slots.has(keyboard.dataset.topologyAnchor), false)
  const badgeTop = (label) => Number(label.style.transform.match(/, ([\d.-]+)px/)[1])
  const ordered = [dispatch, sibling, tall, fourth].sort((a, b) => badgeTop(a) - badgeTop(b))
  for (let index = 1; index < ordered.length; index++) {
    const previous = ordered[index - 1]
    assert.ok(badgeTop(ordered[index]) - badgeTop(previous) >= previous.offsetHeight + 2)
  }

  x = 419
  const center = { x, y: 180, visible: true }
  layoutLabels(
    stage,
    [{ id: 'caller:test', center, rest: center, radius: 30 }],
    new Map([...routes].reverse()),
    50,
    slots,
  )
  assert.deepEqual(calls, [...expected].reverse())
  assert.equal(resume.style.transform, 'translate3d(389.00px, 170.00px, 0)')
  const retained = [sibling, tall, fourth]
  const before = retained.map((label) => label.style.transform)
  routes.delete(dispatch.dataset.topologyAnchor)
  layoutLabels(stage, [], routes, 50, slots)
  assert.deepEqual(retained.map((label) => label.style.transform), before)
  const [addedId, addedRoute] = routeFor(added)
  routes.set(addedId, addedRoute)
  layoutLabels(stage, [], routes, 50, slots)
  assert.deepEqual(retained.map((label) => label.style.transform), before)
  assert.equal(slots.get(addedId), 0)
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
    'resumeStart',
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

test('ZCode timeline groups retained historical stderr around structured steps', () => {
  const first = {
    sequence: 2,
    kind: 'stderr',
    text: '  requestId: undefined,',
    occurred_at: '2026-12-23T00:00:02Z',
  }
  const failure = {
    sequence: 3,
    kind: 'session.updated',
    text: '',
    occurred_at: '2026-12-23T00:00:03Z',
    steps: [{ title: 'Model request failed', state: 'failed' }],
  }
  const last = {
    ...first,
    sequence: 4,
    text: '  error: {',
    occurred_at: '2026-12-23T00:00:04Z',
  }
  const events = [first, failure, last]
  const { timeline, omittedCount } = taskTimeline(events, 'zcode')
  assert.equal(omittedCount, 1)
  assert.equal(timeline.length, 2)
  assert.deepEqual(timeline[0].events, [first, last])
  assert.equal(timeline[0].firstTime, first.occurred_at)
  assert.equal(timeline[0].lastTime, last.occurred_at)
  assert.deepEqual(timeline[1].events, [failure])
  assert.equal(taskTimeline(events, 'codex').timeline.length, 3)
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

test('summary tasks neither raise nor suppress business failure alerts', () => {
  const now = Date.parse('2026-01-02T12:00:00Z')
  const business = {
    ...task,
    kind: 'standard',
    state: 'failed',
    updated_at: new Date(now - 1000).toISOString(),
  }
  const summary = {
    ...business,
    id: 'summary',
    kind: 'context_summary',
    stop_unconfirmed: true,
    updated_at: new Date(now).toISOString(),
  }
  assert.deepEqual(dashboardAlerts([summary], [], [], now), [])
  assert.deepEqual(dashboardAlerts([summary, business], [summary], [], now), [
    business,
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

const routedModel = (id, efforts, known) => ({
  id,
  name: id.slice(id.indexOf('/') + 1),
  reasoning_efforts: efforts,
  default_reasoning_effort: known ? efforts[0] : null,
  reasoning_efforts_known: known,
})
const routedCatalog = (models, fields = {}) => ({
  cli_id: 'deepseek',
  models,
  default_model: models[0]?.id ?? null,
  reasoning_efforts: [],
  model_override: true,
  reasoning_override: true,
  model_list_supported: true,
  detail: 'Harness routes',
  ...fields,
})
const queriedCatalog = (models, fields = {}) =>
  routedCatalog(models, { detail: 'queried route', ...fields })

test('model catalogs expire after five minutes and merged responses follow the latest full catalog', () => {
  const cache = createModelCatalogCache()
  const key = modelCatalogKey('deepseek', 'dsh', '/bin/dsh')
  const other = modelCatalogKey('deepseek', '/opt/dsh', '/bin/dsh')
  cache.set(
    key,
    routedCatalog([
      routedModel('deepseek-official/deepseek-v4', ['max'], true),
      routedModel('openai/gpt-5', [], false),
    ]),
    1000,
  )
  assert.equal(cache.has(key, 1000 + modelCatalogTtlMs - 1), true)
  assert.equal(cache.has(key, 1000 + modelCatalogTtlMs), false)
  assert.equal(cache.get(key, 1000 + modelCatalogTtlMs), undefined)
  assert.notEqual(other, key)
  assert.equal(cache.has(other, 1000), false)

  const merged = cache.merge(
    key,
    queriedCatalog(
      [
        routedModel('deepseek-official/deepseek-v4', [], false),
        routedModel('openai/gpt-5', ['low', 'high'], true),
      ],
      {
        default_model: 'openai/gpt-5',
        reasoning_efforts: ['low', 'high'],
      },
    ),
    2000,
  )
  assert.deepEqual(
    merged.models.map((model) => [
      model.id,
      model.reasoning_efforts,
      model.default_reasoning_effort,
      model.reasoning_efforts_known,
    ]),
    [
      ['deepseek-official/deepseek-v4', [], null, false],
      ['openai/gpt-5', ['low', 'high'], 'low', true],
    ],
  )
  assert.equal(merged.default_model, 'openai/gpt-5')
  assert.equal(merged.detail, 'queried route')
  assert.deepEqual(merged.reasoning_efforts, ['low', 'high'])
  assert.equal(cache.has(key, 1000 + modelCatalogTtlMs - 1), true)
  assert.equal(cache.has(key, 1000 + modelCatalogTtlMs), false)

  const expiredAt = 1000 + modelCatalogTtlMs
  const refreshed = cache.merge(
    key,
    queriedCatalog([routedModel('openai/gpt-5', [], false)]),
    expiredAt,
  )
  assert.deepEqual(
    refreshed.models.map((model) => [
      model.reasoning_efforts,
      model.reasoning_efforts_known,
    ]),
    [[[], false]],
  )
  assert.equal(cache.has(key, expiredAt + modelCatalogTtlMs - 1), true)
  assert.equal(cache.has(key, expiredAt + modelCatalogTtlMs), false)

  const standalone = cache.merge(
    'fresh',
    queriedCatalog([routedModel('openai/gpt-5', ['low'], true)]),
    9000,
  )
  assert.equal(standalone.models.length, 1)
  assert.equal(cache.has('fresh', 9000 + modelCatalogTtlMs - 1), true)
  assert.equal(cache.has('fresh', 9000 + modelCatalogTtlMs), false)
})

test('merging follows the latest full catalog and reuses only confirmed efforts of retained routes', () => {
  const base = routedCatalog(
    [
      routedModel('a/one', ['low'], true),
      routedModel('b/two', ['high'], true),
      routedModel('c/three', [], false),
      routedModel('e/five', ['high'], true),
    ],
    {
      default_model: 'a/one',
      reasoning_efforts: ['low', 'high'],
      detail: 'base',
    },
  )
  const response = queriedCatalog(
    [
      routedModel('a/one', [], false),
      { ...routedModel('c/three', [], false), name: 'Renamed' },
      routedModel('d/four', ['max'], true),
      routedModel('e/five', [], false),
    ],
    { default_model: 'd/four', reasoning_efforts: ['max'] },
  )
  const merged = mergeModelCatalog(base, response)
  assert.deepEqual(
    merged.models.map(({ id }) => id),
    ['a/one', 'c/three', 'd/four', 'e/five'],
  )
  assert.equal(merged.default_model, 'd/four')
  assert.equal(merged.detail, 'queried route')
  assert.deepEqual(merged.reasoning_efforts, ['max'])
  assert.deepEqual(
    merged.models.map((model) => [
      model.name,
      model.reasoning_efforts,
      model.default_reasoning_effort,
      model.reasoning_efforts_known,
    ]),
    [
      ['one', [], null, false],
      ['Renamed', [], null, false],
      ['four', ['max'], 'max', true],
      ['five', ['high'], 'high', true],
    ],
  )
  assert.equal(base.models.length, 4)
  assert.equal(base.models[0].reasoning_efforts_known, true)
  assert.equal(mergeModelCatalog(undefined, response), response)
  const settled = queriedCatalog([routedModel('d/four', ['max'], true)])
  assert.equal(mergeModelCatalog(base, settled), settled)
})

test('a previous DeepSeek default stays unknown after a default change until queried again', async () => {
  const cache = createModelCatalogCache()
  const key = modelCatalogKey('deepseek', 'dsh', '/bin/dsh')
  const previousDefault = routedModel('a/one', ['max'], true)
  const unknown = routedModel('a/one', [], false)
  const nextDefault = routedModel('b/two', ['high'], true)
  const defaultChanged = queriedCatalog([nextDefault, unknown])
  cache.set(
    key,
    routedCatalog([previousDefault, routedModel('b/two', [], false)]),
  )

  const merged = cache.merge(key, defaultChanged)
  const selected = selectCatalogModel(merged, previousDefault.id)
  assert.equal(selected, unknown)
  assert.equal(
    modelChangeEffort('deepseek', selected, 'max', merged),
    'pending',
  )

  const confirmed = routedModel(previousDefault.id, ['low'], true)
  const reloaded = await fetchModelEfforts({
    key,
    cache,
    request: { cli_id: 'deepseek', model: previousDefault.id },
    current: () => true,
    query: async (request) => {
      assert.equal(request.model, unknown.id)
      return queriedCatalog([nextDefault, confirmed])
    },
  })
  assert.equal(reloaded.default_model, nextDefault.id)
  assert.equal(
    selectCatalogModel(cache.get(key), previousDefault.id),
    confirmed,
  )
})

test('DeepSeek exposes no new effort choices when its selected route is unavailable', () => {
  const catalog = routedCatalog([routedModel('a/one', ['low'], true)], {
    reasoning_efforts: ['low', 'high'],
  })
  const capabilities = { reasoning_efforts: ['medium'] }
  for (const availableCatalog of [catalog, undefined]) {
    const model = selectCatalogModel(availableCatalog, 'removed/model')
    assert.equal(model, undefined)
    const fields = {
      cliId: 'deepseek',
      model,
      catalog: availableCatalog,
      capabilities,
    }
    assert.deepEqual(reasoningEffortOptions(fields), {
      state: 'unknown',
      efforts: [],
    })
    assert.deepEqual(reasoningEffortOptions({ ...fields, loading: true }), {
      state: 'loading',
      efforts: [],
    })
    assert.equal(
      modelChangeEffort('deepseek', model, 'max', availableCatalog),
      'keep',
    )
  }
})

test('CLIs with legacy model selection still use CLI-level efforts for unlisted models', () => {
  const catalog = { reasoning_efforts: ['low', 'high'], models: [] }
  const capabilities = { reasoning_efforts: ['medium'] }
  for (const cliId of ['codex', 'antigravity', 'zcode', 'hermes', 'claude']) {
    const fields = { cliId, model: undefined }
    assert.deepEqual(
      reasoningEffortOptions({ ...fields, catalog, capabilities }),
      {
        state: 'legacy',
        efforts: ['low', 'high'],
      },
    )
    assert.deepEqual(reasoningEffortOptions({ ...fields, capabilities }), {
      state: 'legacy',
      efforts: ['medium'],
    })
    assert.deepEqual(reasoningEffortOptions(fields), {
      state: 'legacy',
      efforts: [],
    })
    assert.equal(modelChangeEffort(cliId, undefined, 'max', catalog), 'clear')
    assert.equal(modelChangeEffort(cliId, undefined, 'high', catalog), 'keep')
    assert.equal(modelChangeEffort(cliId, undefined, 'max'), 'keep')
  }
})

test('reasoning effort availability distinguishes known, loading, unknown, unsupported and legacy states', () => {
  const catalog = { reasoning_efforts: ['low', 'high'], models: [] }
  const capabilities = { reasoning_efforts: ['medium'] }
  const options = (model, fields = {}) =>
    reasoningEffortOptions({ cliId: 'deepseek', model, catalog, ...fields })
  assert.deepEqual(options(routedModel('a/one', ['low', 'high'], true)), {
    state: 'known',
    efforts: ['low', 'high'],
  })
  assert.deepEqual(options(routedModel('a/one', [], true)), {
    state: 'unsupported',
    efforts: [],
  })
  const unknown = routedModel('a/one', [], false)
  assert.deepEqual(options(unknown, { loading: true }), {
    state: 'loading',
    efforts: [],
  })
  assert.deepEqual(options(unknown), { state: 'unknown', efforts: [] })
  assert.deepEqual(options(routedModel('a/one', ['max'], false)), {
    state: 'unknown',
    efforts: [],
  })
  assert.deepEqual(
    options(unknown, { catalog: undefined, capabilities, loading: true }),
    { state: 'loading', efforts: [] },
  )
  assert.deepEqual(options(unknown, { catalog: undefined, capabilities }), {
    state: 'unknown',
    efforts: [],
  })
  const codex = {
    id: 'gpt-5',
    name: 'GPT-5',
    reasoning_efforts: ['low'],
    default_reasoning_effort: null,
    reasoning_efforts_known: null,
  }
  const legacyOptions = (model) => options(model, { cliId: 'codex' })
  assert.deepEqual(legacyOptions(codex), { state: 'legacy', efforts: ['low'] })
  assert.deepEqual(legacyOptions({ ...codex, reasoning_efforts: [] }), {
    state: 'legacy',
    efforts: [],
  })
  assert.deepEqual(
    legacyOptions({ ...codex, reasoning_efforts_known: undefined }),
    {
      state: 'legacy',
      efforts: ['low'],
    },
  )
})

test('switching models clears the saved effort only after the new model is confirmed to reject it', () => {
  const catalog = { reasoning_efforts: ['low', 'high'] }
  const change = (model, effort) =>
    modelChangeEffort('deepseek', model, effort, catalog)
  assert.equal(
    change(routedModel('a/one', ['low', 'high'], true), 'max'),
    'clear',
  )
  assert.equal(
    change(routedModel('a/one', ['low', 'max'], true), 'max'),
    'keep',
  )
  assert.equal(change(routedModel('a/one', [], true), 'max'), 'clear')
  assert.equal(change(routedModel('a/one', [], false), 'max'), 'pending')
  assert.equal(change(routedModel('a/one', ['low'], false), 'max'), 'pending')
  assert.equal(change(routedModel('a/one', [], false), null), 'keep')
  const legacy = (efforts) => ({
    id: 'gpt-5',
    name: 'GPT-5',
    reasoning_efforts: efforts,
    default_reasoning_effort: null,
  })
  assert.equal(
    modelChangeEffort('codex', legacy(['low']), 'max', catalog),
    'clear',
  )
  assert.equal(
    modelChangeEffort('codex', legacy(['low', 'max']), 'max', catalog),
    'keep',
  )
  assert.equal(modelChangeEffort('codex', legacy([]), 'max', catalog), 'clear')
  assert.equal(change(undefined, null), 'keep')
  assert.equal(change(undefined, ''), 'keep')
})

test('an old effort blocks applying during per-model lookup and unblocks on confirmation, failure or clear', () => {
  const unknown = routedModel('b/two', [], false)
  const pending = { model: unknown.id, effort: 'max' }
  const unsupported = routedModel(unknown.id, ['low', 'high'], true)
  const compatible = routedModel(unknown.id, ['low', 'max'], true)
  assert.equal(settlePendingEffort(pending, unknown, 'max', true), 'pending')
  assert.equal(settlePendingEffort(pending, unknown, 'max', false), 'keep')
  assert.equal(settlePendingEffort(pending, unknown, null, true), 'keep')
  assert.equal(settlePendingEffort(pending, unsupported, 'max', false), 'clear')
  assert.equal(settlePendingEffort(pending, compatible, 'max', false), 'keep')
  assert.equal(settlePendingEffort(pending, unsupported, 'low', false), 'keep')
  assert.equal(settlePendingEffort(pending, unsupported, null, false), 'keep')
  assert.equal(settlePendingEffort(null, unsupported, 'max', false), 'keep')
  assert.equal(settlePendingEffort(pending, undefined, 'max', false), 'keep')
  const other = routedModel('c/three', [], false)
  assert.equal(settlePendingEffort(pending, other, 'max', true), 'keep')
  const noEfforts = routedModel(unknown.id, [], true)
  assert.equal(settlePendingEffort(pending, noEfforts, 'max', false), 'clear')
})

test('only confirmed model efforts can mark a saved effort unsupported', () => {
  assert.equal(
    effortUnsupported(routedModel('a/one', ['low'], true), 'max'),
    true,
  )
  assert.equal(
    effortUnsupported(routedModel('a/one', ['low'], true), null),
    false,
  )
  assert.equal(
    effortUnsupported(routedModel('a/one', ['low'], true), undefined),
    false,
  )
  assert.equal(effortUnsupported(routedModel('a/one', [], false), 'max'), false)
  assert.equal(
    effortUnsupported(routedModel('a/one', ['max'], null), 'max'),
    false,
  )
  assert.equal(effortUnsupported(undefined, 'max'), false)
})

test('the effective catalog model follows the override, the CLI fallback and the catalog default', () => {
  const models = [
    routedModel('a/one', ['low'], true),
    routedModel('b/two', ['high'], true),
  ]
  const catalog = routedCatalog(models)
  assert.equal(selectCatalogModel(catalog, ' b/two '), models[1])
  assert.equal(selectCatalogModel(catalog, null, 'b/two'), models[1])
  assert.equal(selectCatalogModel(catalog, '', 'a/one'), models[0])
  assert.equal(selectCatalogModel(catalog, null, null), models[0])
  assert.equal(selectCatalogModel(catalog, 'deepseek-chat'), undefined)
  assert.equal(selectCatalogModel(undefined, 'a/one'), undefined)
  assert.equal(selectCatalogModel(routedCatalog([]), null), undefined)
})

test('a late response for a previous model never reaches the cache or the published catalog', async () => {
  const cache = createModelCatalogCache()
  const key = modelCatalogKey('deepseek', 'dsh', '/bin/dsh')
  const requests = new Map()
  const query = (request) =>
    new Promise((resolve) => requests.set(request.model, resolve))
  const catalogs = []
  const context = {
    key,
    cache,
    query,
    publish: (catalog) => catalogs.push(catalog),
  }
  const request = { cli_id: 'deepseek', executable: 'dsh', refresh: false }
  const loaded = fetchModelCatalog({
    ...context,
    request,
    current: () => true,
  })
  requests.get(undefined)(
    routedCatalog([routedModel('a/one', [], false), routedModel('b/two', [], false)]),
  )
  assert.equal(await loaded, cache.get(key))
  assert.equal(catalogs.length, 1)

  const published = []
  let generation = 0
  const loadEfforts = (model) => {
    const token = ++generation
    return fetchModelEfforts({
      ...context,
      request: { ...request, model },
      current: () => token === generation,
      publish: (catalog) => published.push(catalog),
    })
  }
  const first = loadEfforts('a/one')
  const second = loadEfforts('b/two')
  assert.deepEqual([...requests.keys()], [undefined, 'a/one', 'b/two'])
  requests.get('b/two')(
    queriedCatalog([
      routedModel('a/one', [], false),
      routedModel('b/two', ['high'], true),
    ]),
  )
  const latest = await second
  assert.deepEqual(
    latest.models.map(({ id, reasoning_efforts_known }) => [
      id,
      reasoning_efforts_known,
    ]),
    [
      ['a/one', false],
      ['b/two', true],
    ],
  )
  requests.get('a/one')(
    queriedCatalog([
      routedModel('a/one', ['max'], true),
      routedModel('b/two', [], false),
    ]),
  )
  assert.equal(await first, undefined)
  assert.equal(published.length, 1)
  assert.equal(published[0], latest)
  assert.equal(cache.get(key), latest)
  assert.deepEqual(
    latest.models.map(({ reasoning_efforts }) => reasoning_efforts),
    [[], ['high']],
  )

  const third = loadEfforts('a/one')
  requests.get('a/one')(
    queriedCatalog([
      routedModel('b/two', [], false),
      routedModel('a/one', ['max'], true),
    ]),
  )
  assert.deepEqual(
    (await third).models.map(({ id, reasoning_efforts }) => [
      id,
      reasoning_efforts,
    ]),
    [
      ['b/two', ['high']],
      ['a/one', ['max']],
    ],
  )
  assert.equal(published.length, 2)

  const stale = fetchModelCatalog({
    ...context,
    request,
    current: () => false,
  })
  requests.get(undefined)(routedCatalog([routedModel('c/three', ['low'], true)]))
  assert.equal(await stale, undefined)
  assert.equal(cache.get(key), published[1])
  assert.equal(catalogs.length, 1)
})

test('a refresh that returns after unmounting never writes the shared cache or publishes', async () => {
  const cache = createModelCatalogCache()
  const key = modelCatalogKey('deepseek', 'dsh', '/bin/dsh')
  const cached = queriedCatalog([routedModel('a/one', ['low'], true)])
  cache.set(key, cached, 1000)
  const requests = []
  const query = (request) =>
    new Promise((resolve) => requests.push({ request, resolve }))
  const published = []
  let generation = 0
  const refresh = fetchModelCatalog({
    key,
    cache,
    query,
    request: { cli_id: 'deepseek', executable: 'dsh', refresh: true },
    current: () => generation === 0,
    publish: (catalog) => published.push(catalog),
  })
  assert.equal(cache.has(key, 2000), true)
  assert.deepEqual(requests.map(({ request }) => request.refresh), [true])
  generation += 1
  requests[0].resolve(queriedCatalog([routedModel('b/two', ['high'], true)]))
  assert.equal(await refresh, undefined)
  assert.deepEqual(published, [])
  assert.equal(cache.get(key, 2000), cached)
})

test('only the newest request for a key updates the shared cache when responses arrive out of order', async () => {
  const cache = createModelCatalogCache()
  const key = modelCatalogKey('deepseek', 'dsh', '/bin/dsh')
  const requests = []
  const query = (request) =>
    new Promise((resolve) => requests.push({ request, resolve }))
  const published = []
  const context = {
    key,
    cache,
    query,
    publish: (catalog) => published.push(catalog),
  }
  const request = { cli_id: 'deepseek', executable: 'dsh', refresh: false }
  const older = queriedCatalog([routedModel('a/one', ['low'], true)])
  const newer = queriedCatalog([routedModel('b/two', ['high'], true)])
  const left = fetchModelCatalog({
    ...context,
    request,
    current: () => true,
  })
  const right = fetchModelCatalog({
    ...context,
    request,
    current: () => true,
  })
  requests[0].resolve(older)
  assert.equal(await left, undefined)
  assert.deepEqual(published, [])
  requests[1].resolve(newer)
  assert.equal(await right, newer)
  assert.equal(cache.get(key), newer)
  assert.deepEqual(published, [newer])

  const other = modelCatalogKey('deepseek', '/opt/dsh', '/bin/dsh')
  const detached = fetchModelCatalog({
    ...context,
    key: other,
    request,
    current: () => true,
  })
  requests[2].resolve(older)
  assert.equal(await detached, older)
  assert.equal(cache.get(other), older)

  const newest = queriedCatalog([routedModel('c/three', ['max'], true)])
  const late = fetchModelEfforts({
    ...context,
    request: { ...request, model: 'b/two' },
    current: () => true,
  })
  const latest = fetchModelCatalog({
    ...context,
    request,
    current: () => true,
  })
  requests[4].resolve(newest)
  assert.equal(await latest, newest)
  requests[3].resolve(
    queriedCatalog([
      routedModel('b/two', ['low'], true),
      routedModel('c/three', [], false),
    ]),
  )
  assert.equal(await late, undefined)
  assert.equal(cache.get(key), newest)
  assert.deepEqual(published, [newer, older, newest])
})

test('DeepSeek routes keep provider identity and flag legacy bare model IDs', () => {
  assert.equal(isLegacyBareModel('deepseek', 'deepseek-chat'), true)
  assert.equal(isLegacyBareModel('deepseek', ' deepseek-chat '), true)
  assert.equal(isLegacyBareModel('deepseek', 'deepseek-official/deepseek-chat'), false)
  for (const model of [null, undefined, '', '  '])
    assert.equal(isLegacyBareModel('deepseek', model), false)
  assert.equal(isLegacyBareModel('codex', 'gpt-5'), false)
  assert.equal(
    routedModelLabel('deepseek-official/deepseek-v4', 'DeepSeek V4'),
    'DeepSeek V4 · deepseek-official',
  )
  assert.equal(
    routedModelLabel('deepseek-account/deepseek-v4', 'DeepSeek V4'),
    'DeepSeek V4 · deepseek-account',
  )
  assert.equal(routedModelLabel('openai/gpt-5', 'gpt-5'), 'gpt-5 · openai')
  assert.equal(routedModelLabel('openai/gpt-5', ''), 'gpt-5 · openai')
  assert.equal(routedModelLabel('openai/gpt-5', 'openai/gpt-5'), 'openai/gpt-5')
  assert.equal(
    routedModelLabel('private%2Fedge%252F%25/org/model', 'Org Model'),
    'Org Model · private/edge%2F%',
  )
  assert.equal(routedModelLabel('gpt-5', 'GPT-5'), 'GPT-5')
  assert.equal(routedModelLabel('gpt-5', ''), 'gpt-5')
})

test('DeepSeek model settings explain managed credentials and on-demand effort lookups', (context) => {
  const previous = getLocale()
  context.after(() => setLocale(previous))
  setLocale('zh-CN')
  assert.match(translate('cli.harnessProfiles'), /模型与认证配置由 Harness Web 管理/)
  assert.match(translate('models.deepseekHint'), /按需查询.*推理强度/)
  assert.match(
    translate('models.legacyBareModel', { model: 'deepseek-chat' }),
    /「deepseek-chat」.*旧格式/,
  )
  assert.match(translate('models.effortLoadFailed', { error: 'offline' }), /offline.*刷新/)
  const zhHint = translate('models.deepseekEffortHint')
  assert.match(zhHint, /同一路由.*Harness Web/)
  assert.match(zhHint, /切换模型或提供商.*默认值/)
  assert.match(zhHint, /Agent 预设.*CLI 配置/)
  assert.doesNotMatch(zhHint, /留空沿用 Harness Web 的设置/)
  setLocale('en')
  assert.match(translate('cli.harnessProfiles'), /managed in Harness Web/)
  assert.match(translate('models.deepseekHint'), /queried on demand/)
  assert.match(
    translate('models.legacyBareModel', { model: 'deepseek-chat' }),
    /"deepseek-chat".*outdated format/,
  )
  const enHint = translate('models.deepseekEffortHint')
  assert.match(enHint, /same route.*Harness Web/)
  assert.match(enHint, /switching models or providers.*default/)
  assert.match(enHint, /Agent preset.*CLI/)
  assert.doesNotMatch(enHint, /leave empty to use the Harness Web settings/)
  for (const key of [
    'models.deepseekEffortHint',
    'models.effortLoading',
    'models.effortLoadFailed',
    'models.effortUnsupported',
  ])
    assert.ok(translate(key))
})

test('DeepSeek profile follows the reported ACP capability and the saved mode', () => {
  const cli = {
    id: 'deepseek',
    executable: 'dsh',
    enabled: true,
    permission: 'read_only',
    interactive_approval: false,
  }
  const enabled = { ...cli, interactive_approval: true }
  const capable = { capabilities: { interactive_approval: true } }
  for (const status of [
    undefined,
    { capabilities: {} },
    { capabilities: { interactive_approval: false } },
  ]) {
    assert.equal(approvalChannel(cli, status), null)
    assert.equal(approvalChannel(enabled, status), null)
  }
  assert.equal(approvalChannel({ ...enabled, id: 'codex' }, capable), null)
  assert.equal(approvalChannel(cli, capable), 'headless')
  assert.equal(
    approvalChannel({ ...cli, auto_review: true }, capable),
    'headless',
  )
  assert.equal(approvalChannel(enabled, capable), 'acp')
})

test('CLI permission saves normalize legacy settings and keep inactive sandbox drafts', () => {
  const old = { id: 'codex', interactive_approval: true }
  assert.deepEqual(normalizeCliPermissions(old), {
    ...old,
    auto_review: false,
    codex_sandbox: { network_access: false, writable_roots: [] },
    antigravity_sandbox: { allowed_domains: [], writable_roots: [] },
    deepseek_sandbox: { writable_roots: [] },
  })
  assert.deepEqual(
    normalizeCliPermissions({
      id: 'antigravity',
      permission: 'read_only',
      interactive_approval: true,
      auto_review: true,
      antigravity_sandbox: {
        allowed_domains: [
          ' Example.COM. ',
          '',
          'example.com',
          'API.example.org',
        ],
        writable_roots: ['  /tmp/sandbox  ', ' '],
      },
    }),
    {
      id: 'antigravity',
      permission: 'read_only',
      interactive_approval: true,
      auto_review: false,
      codex_sandbox: { network_access: false, writable_roots: [] },
      antigravity_sandbox: {
        allowed_domains: ['example.com', 'api.example.org'],
        writable_roots: ['/tmp/sandbox'],
      },
      deepseek_sandbox: { writable_roots: [] },
    },
  )
  for (const id of [
    'codex',
    'antigravity',
    'deepseek',
    'zcode',
    'hermes',
    'claude',
  ]) {
    const eligible = ['codex', 'antigravity', 'deepseek'].includes(id)
    assert.equal(hasApprovalModes(id), eligible)
    assert.equal(
      normalizeCliPermissions({
        id,
        permission: 'read_only',
        auto_review: true,
      }).auto_review,
      eligible,
    )
  }
  const deepseek = {
    id: 'deepseek',
    permission: 'read_only',
    auto_review: true,
    deepseek_sandbox: { writable_roots: [' ', ' /tmp/extra ', '/tmp/other'] },
  }
  for (const interactive_approval of [false, true]) {
    const saved = normalizeCliPermissions({ ...deepseek, interactive_approval })
    assert.equal(saved.interactive_approval, interactive_approval)
    assert.equal(saved.auto_review, !interactive_approval)
    assert.deepEqual(saved.deepseek_sandbox, {
      writable_roots: ['/tmp/extra', '/tmp/other'],
    })
  }
  const zcode = normalizeCliPermissions({
    id: 'zcode',
    interactive_approval: true,
    auto_review: true,
  })
  assert.equal(zcode.interactive_approval, true)
  assert.equal(zcode.auto_review, false)
})

test('Antigravity domain validation limits normalized hostnames', () => {
  const domains = Array.from({ length: 32 }, (_, i) => `host-${i}.example.com`)
  assert.equal(antigravityDomainsError(), undefined)
  assert.equal(
    antigravityDomainsError([...domains, ' HOST-0.EXAMPLE.COM. ']),
    undefined,
  )
  assert.equal(antigravityDomainsError(['0xface.example.com']), undefined)
  assert.equal(
    antigravityDomainsError([...domains, 'extra.example.com']),
    'cli.antigravityDomainsLimit',
  )
  for (const domain of [
    'https://example.com',
    'example.com/path',
    'example.com:443',
    '*.example.com',
    '127.0.0.1',
    'example.001',
    '0x7f000001',
    'example.0XCAFE.',
    'example.0x',
    '[::1]',
    'foo..example.com',
    '-foo.example.com',
    '.',
    'example.com,another.com',
    `${'x'.repeat(64)}.example.com`,
  ]) {
    assert.equal(
      antigravityDomainsError([domain]),
      'cli.antigravityDomainsInvalid',
      domain,
    )
  }
})

function renderCliSetting(Component, props) {
  return renderToStaticMarkup(
    createElement(
      I18nProvider,
      null,
      createElement(
        ToastProvider,
        null,
        createElement(TooltipProvider, null, createElement(Component, props)),
      ),
    ),
  )
}

const approvalChoice = (markup, label) =>
  markup.match(new RegExp(`<button[^>]+>${label}</button>`))?.[0] ?? ''

test('approval choices and Antigravity fields reflect read-only, ACP and capability availability', (context) => {
  const previous = getLocale()
  context.after(() => setLocale(previous))
  setLocale('en')
  const render = renderCliSetting
  const choice = approvalChoice
  const cli = { id: 'antigravity', permission: 'allow_edits' }
  const capabilities = { auto_review: true, interactive_approval: true }
  const props = { cli, capabilities, disabled: false, onChange() {} }
  const markup = render(ApprovalModeSetting, props)
  assert.match(choice(markup, 'Default'), /data-state="on"/)
  assert.match(choice(markup, 'Native auto-review'), /data-state="off"/)
  assert.match(markup, /standard channel supports output schemas/)
  assert.doesNotMatch(markup, /may approve actions outside the sandbox/)
  const auto = render(ApprovalModeSetting, {
    ...props,
    cli: { ...cli, auto_review: true },
  })
  assert.match(auto, /may approve actions outside the sandbox/)
  assert.match(auto, /depends on your platform account/)
  const unavailable = render(ApprovalModeSetting, {
    ...props,
    capabilities: { ...capabilities, auto_review: false },
    cli: { ...cli, auto_review: true },
  })
  assert.match(unavailable, /Native auto-review is unavailable/)
  assert.match(choice(unavailable, 'Native auto-review'), /disabled=""/)
  assert.match(choice(unavailable, 'Native auto-review'), /data-state="on"/)
  assert.doesNotMatch(choice(unavailable, 'Manual approval'), /disabled=""/)
  const readOnly = render(ApprovalModeSetting, {
    ...props,
    cli: { ...cli, permission: 'read_only', auto_review: true },
  })
  assert.match(readOnly, /Native auto-review is inactive in read-only runs/)
  assert.match(readOnly, /Your selection is kept/)
  assert.doesNotMatch(readOnly, /may approve actions outside the sandbox/)
  assert.doesNotMatch(choice(readOnly, 'Default'), /disabled=""/)
  assert.doesNotMatch(choice(readOnly, 'Manual approval'), /disabled=""/)
  assert.match(choice(readOnly, 'Native auto-review'), /disabled=""/)
  assert.match(choice(readOnly, 'Native auto-review'), /data-state="on"/)
  const readOnlyManual = render(ApprovalModeSetting, {
    ...props,
    cli: { ...cli, permission: 'read_only', interactive_approval: true },
  })
  assert.match(choice(readOnlyManual, 'Manual approval'), /data-state="on"/)
  assert.doesNotMatch(choice(readOnlyManual, 'Default'), /disabled=""/)
  assert.match(readOnlyManual, /Uses ACP and denies all approval requests/)
  assert.match(readOnlyManual, /Select Default to use an output schema/)

  const sandboxCli = {
    ...cli,
    antigravity_sandbox: {
      allowed_domains: ['api.example.com'],
      writable_roots: ['/tmp/extra'],
    },
  }
  const sandbox = render(SandboxSettings, { ...props, cli: sandboxCli })
  assert.match(sandbox, /Allow sandboxed commands to access these domains/)
  assert.match(sandbox, /includes its subdomains/)
  assert.match(sandbox, /allowed-domains[^>]*>api.example.com<\/textarea>/)
  const acp = render(SandboxSettings, {
    ...props,
    cli: { ...sandboxCli, interactive_approval: true },
  })
  assert.match(acp, /Manual approval uses ACP/)
  assert.match(
    acp,
    /allowed-domains[^>]*disabled=""[^>]*>api.example.com<\/textarea>/,
  )
  assert.match(acp, /writable-roots[^>]*>\/tmp\/extra<\/textarea>/)
  assert.doesNotMatch(acp, /writable-roots[^>]*disabled=""/)
  const readOnlySandbox = render(SandboxSettings, {
    ...props,
    cli: { ...sandboxCli, permission: 'read_only' },
  })
  assert.doesNotMatch(readOnlySandbox, /<textarea/)
  for (const override of [
    { interactive_approval: true },
    { permission: 'read_only' },
    { permission: 'read_only', interactive_approval: true },
  ]) {
    const invalid = render(SandboxSettings, {
      ...props,
      cli: {
        ...sandboxCli,
        ...override,
        antigravity_sandbox: {
          ...sandboxCli.antigravity_sandbox,
          allowed_domains: ['0x7f000001'],
        },
      },
    })
    const domains =
      invalid.match(/<textarea[^>]*id="antigravity-allowed-domains"[^>]*>/)?.[0] ??
      ''
    assert.match(domains, /aria-invalid="true"/)
    assert.doesNotMatch(domains, /disabled=""/)
    assert.match(invalid, /id="antigravity-allowed-domains-error"/)
    if (override.permission === 'read_only')
      assert.doesNotMatch(
        invalid,
        /<textarea[^>]*id="antigravity-writable-roots"/,
      )
  }
})

function renderPermissionPage(cli, capabilities) {
  return renderCliSetting(CliPage, {
    cli: { model: null, reasoning_effort: null, enabled: true, ...cli },
    status: { config: cli, resolved_path: null, capabilities },
    connections: { clients: [], results: {} },
    disabled: false,
    onCliChange() {},
  })
}

test('DeepSeek offers three modes and keeps additional directories visible when inactive', (context) => {
  const previous = getLocale()
  context.after(() => setLocale(previous))
  setLocale('en')
  const cli = { id: 'deepseek', executable: 'dsh', permission: 'allow_edits' }
  const capabilities = { interactive_approval: true, auto_review: true }
  const roots = /<textarea[^>]*id="deepseek-writable-roots"[^>]*>/
  const legacy = renderPermissionPage(cli, capabilities)
  assert.match(approvalChoice(legacy, 'Default'), /data-state="on"/)
  assert.doesNotMatch(
    approvalChoice(legacy, 'Native auto-review'),
    /disabled=""/,
  )
  assert.match(legacy, /Native auto-review is off by default/)
  assert.doesNotMatch(legacy.match(roots)?.[0] ?? '', /disabled=""/)
  assert.doesNotMatch(legacy, /codex-network-access|antigravity-allowed-domains/)

  const configured = {
    ...cli,
    deepseek_sandbox: { writable_roots: ['/tmp/extra'] },
  }
  const writable = renderPermissionPage(configured, capabilities)
  assert.match(writable, /deepseek-writable-roots[^>]*>\/tmp\/extra<\/textarea>/)
  assert.doesNotMatch(writable.match(roots)?.[0] ?? '', /disabled=""/)
  for (const [override, label] of [
    [{ interactive_approval: true }, 'Manual approval'],
    [{ auto_review: true }, 'Native auto-review'],
    [{ permission: 'read_only' }, 'Default'],
    [{ permission: 'read_only', auto_review: true }, 'Native auto-review'],
  ]) {
    const markup = renderPermissionPage(
      { ...configured, ...override },
      capabilities,
    )
    assert.match(approvalChoice(markup, label), /data-state="on"/)
    assert.match(markup.match(roots)?.[0] ?? '', /disabled=""/)
    assert.match(markup, /deepseek-writable-roots[^>]*>\/tmp\/extra<\/textarea>/)
    assert.match(markup, /Your directories are kept/)
    if (override.interactive_approval) {
      assert.match(
        markup,
        /ACP uses a read-only base sandbox.*deny all permission escalations.*one-time approval.*workspace-write/,
      )
      assert.match(
        translate('cli.deepseekApprovalResume'),
        /Headless and ACP.*same channel.*new session or a handoff/,
      )
    } else if (override.permission === 'read_only') {
      assert.match(approvalChoice(markup, 'Native auto-review'), /disabled=""/)
      assert.match(markup, /Native auto-review is inactive/)
      if (override.auto_review) assert.match(markup, /Your selection is kept/)
    } else {
      assert.match(
        markup,
        /experimental native auto-review plugin in dsh 0\.3\.0-rc\.4 or later.*reviews tool requests one at a time.*full access and no file sandbox.*outside the workspace/,
      )
    }
  }
  const unsupported = renderPermissionPage(cli, { interactive_approval: true })
  assert.match(approvalChoice(unsupported, 'Native auto-review'), /disabled=""/)
  setLocale('zh-CN')
  assert.match(
    renderPermissionPage({ ...configured, auto_review: true }, capabilities),
    /dsh 0\.3\.0-rc\.4 或更高版本.*原生自动审查实验插件.*逐次审查.*完全访问权限.*工作区之外.*没有文件沙箱/,
  )
  assert.match(
    renderPermissionPage(
      { ...configured, interactive_approval: true },
      capabilities,
    ),
    /ACP.*只读.*拒绝所有提权.*工作区写入.*逐次批准/,
  )
})

test('ZCode shows only the native one-time approval switch when supported', (context) => {
  const previous = getLocale()
  context.after(() => setLocale(previous))
  setLocale('en')
  const cli = { id: 'zcode', executable: 'zcode', permission: 'allow_edits' }
  const switchMarkup = (markup) =>
    markup.match(/<button[^>]*id="interactive-approval"[^>]*>/)?.[0] ?? ''
  const supported = { interactive_approval: true, auto_review: false }
  const initial = renderPermissionPage(cli, supported)
  assert.match(switchMarkup(initial), /aria-checked="false"/)
  assert.doesNotMatch(switchMarkup(initial), /disabled=""/)
  assert.match(
    initial,
    /Manual approval in ZCode 0\.18\.4 requires an enabled, usable API Key provider.*only use a personal Coding Plan, leave approval off.*no model override, app-server selects an available model/,
  )
  assert.match(
    initial,
    /approve once or deny native requests for workspace Write, Edit, and restricted Bash/,
  )
  assert.doesNotMatch(
    initial,
    /set as the default|Native auto-review|Approval mode|Additional writable directories/,
  )
  const enabled = { ...cli, interactive_approval: true }
  const withApproval = renderPermissionPage(enabled, supported)
  assert.match(switchMarkup(withApproval), /aria-checked="true"/)
  assert.match(initial, /Choose a personal Coding Plan model/)
  assert.match(
    withApproval,
    /listed GLM model only if the current API Key provider supports it.*another model, leave the override blank and use the app-server settings/,
  )
  assert.doesNotMatch(withApproval, /Choose a personal Coding Plan model/)
  assert.match(switchMarkup(renderPermissionPage(enabled, {})), /disabled=""/)
  setLocale('zh-CN')
  assert.match(
    renderPermissionPage(cli, supported),
    /ZCode 0\.18\.4.*启用可用的 API Key 提供商.*仅使用个人编程套餐时，请关闭审批.*模型覆盖留空时沿用 app-server 的可用模型.*工作区内的 Write、Edit 和受限 Bash.*单次批准或拒绝/,
  )
  assert.match(
    renderPermissionPage(enabled, supported),
    /当前 API Key 提供商支持所选 GLM 模型时才使用覆盖.*其他模型时，请将覆盖留空，沿用 app-server 设置/,
  )
})

test('activity shows recorded sandbox counts and labels native auto-review as requested', (context) => {
  const previous = getLocale()
  context.after(() => setLocale(previous))
  setLocale('en')
  const rows = (cli_id, permission_context, extra) =>
    taskPolicyRows({ cli_id, permission_context, ...extra })
  assert.deepEqual(rows('deepseek'), [])
  assert.deepEqual(rows('deepseek', { native_mode: 'read-only + ask' }), [])
  assert.deepEqual(rows('antigravity', { native_mode: 'plan' }), [])
  assert.deepEqual(
    rows('antigravity', {
      auto_review: true,
      antigravity_sandbox: { allowed_domain_count: 2, writable_root_count: 0 },
    }),
    [
      { label: 'Native auto-review', value: 'Requested' },
      { label: 'Allowed network domains', value: '2' },
      { label: 'Additional writable directories', value: '0' },
    ],
  )
  assert.deepEqual(
    rows('codex', {
      auto_review: false,
      codex_sandbox: { network_access: true, writable_root_count: 1 },
    }),
    [
      { label: 'Sandbox network access', value: 'Enabled' },
      { label: 'Additional writable directories', value: '1' },
    ],
  )
  for (const count of [0, 2]) {
    assert.deepEqual(
      rows('deepseek', { deepseek_sandbox: { writable_root_count: count } }),
      [{ label: 'Additional writable directories', value: String(count) }],
    )
  }
  assert.deepEqual(
    rows('zcode', undefined, {
      permission: 'allow_edits',
      interactive_approval: true,
    }),
    [
      {
        label: 'Approval policy',
        value: 'One-time decisions on workspace Write, Edit, and restricted Bash requests',
      },
    ],
  )
  assert.deepEqual(
    rows('zcode', undefined, {
      permission: 'read_only',
      interactive_approval: true,
    }),
    [],
  )
  setLocale('zh-CN')
  assert.deepEqual(rows('codex', { auto_review: true }), [
    { label: '原生自动审查', value: '已请求' },
  ])
  assert.deepEqual(rows('deepseek', { auto_review: true }), [
    { label: '原生自动审查', value: '已请求' },
    { label: '获准工具的执行权限', value: '完全访问，无文件沙箱' },
  ])
})

test('read-only + ask rounds explain the sandbox policy by task permission', (context) => {
  const previous = getLocale()
  context.after(() => setLocale(previous))
  setLocale('zh-CN')
  assert.equal(approvalSandbox(task), null)
  assert.equal(
    approvalSandbox({ ...task, permission_context: { native_mode: undefined } }),
    null,
  )
  const permissionContext = {
    configured: 'allow_edits',
    requested: null,
    source: 'settings',
    settings_revision: 3,
    native_mode: 'read-only + ask',
  }
  const ask = { ...task, permission: 'allow_edits', permission_context: permissionContext }
  const readOnly = { ...ask, permission: 'read_only' }
  for (const native_mode of ['read-only', 'workspace-write', 'plan', 'default', null]) {
    for (const record of [ask, readOnly]) {
      assert.equal(
        approvalSandbox({
          ...record,
          permission_context: { ...permissionContext, native_mode },
        }),
        null,
      )
    }
  }
  const zh = approvalSandbox(ask)
  assert.equal(
    zh.notice,
    'ACP 审批模式：基础沙箱为只读，申请工作区写权限的操作需逐次人工批准。',
  )
  assert.doesNotMatch(zh.notice, /或命令/)
  assert.match(zh.grant, /只读.*本次/)
  assert.deepEqual(zh.rows, [
    { label: '原生基础沙箱', value: '只读' },
    { label: '审批策略', value: '申请工作区写权限的操作需逐次人工批准' },
  ])
  const zhReadOnly = approvalSandbox(readOnly)
  assert.equal(
    zhReadOnly.notice,
    'ACP 审批模式：基础沙箱为只读，所有提权请求均自动拒绝。',
  )
  assert.doesNotMatch(zhReadOnly.notice, /人工批准/)
  assert.deepEqual(zhReadOnly.rows, [
    { label: '原生基础沙箱', value: '只读' },
    { label: '审批策略', value: '所有提权请求均自动拒绝' },
  ])
  setLocale('en')
  const en = approvalSandbox(ask)
  assert.equal(
    en.notice,
    'ACP approval mode: the base sandbox is read-only. Operations that request workspace-write access need one-time approval',
  )
  assert.match(en.grant, /base sandbox is read-only.*only to this action/)
  assert.deepEqual(en.rows, [
    { label: 'Native base sandbox', value: 'Read only' },
    {
      label: 'Approval policy',
      value: 'Operations that request workspace-write access need one-time approval',
    },
  ])
  const enReadOnly = approvalSandbox(readOnly)
  assert.equal(
    enReadOnly.notice,
    'ACP approval mode: the base sandbox is read-only. All permission escalation requests are denied automatically',
  )
  assert.deepEqual(enReadOnly.rows, [
    { label: 'Native base sandbox', value: 'Read only' },
    {
      label: 'Approval policy',
      value: 'All permission escalation requests are denied automatically',
    },
  ])
})

test('approval cards settle on one status for approval, denial, withdrawal, timeout and cancellation', (context) => {
  const previous = getLocale()
  context.after(() => setLocale(previous))
  for (const cli_id of ['deepseek', 'codex', 'antigravity']) {
    const live = { ...task, cli_id, state: 'waiting_input' }
    assert.equal(approvalStatus(live, approval, false), 'pending')
    assert.equal(approvalStatus(live, approval, true), 'sent')
    assert.equal(approvalStatus(live, { ...approval, detail: null }, false), 'closed')
    assert.equal(approvalStatus(live, { ...approval, detail: '' }, false), 'closed')
    for (const state of ['running', 'failed', 'cancelled', 'cancelling', 'interrupted']) {
      assert.equal(approvalStatus({ ...live, state }, approval, false), 'closed')
      assert.equal(approvalStatus({ ...live, state }, approval, true), 'sent')
    }
    for (const decision of ['approve_once', 'deny']) {
      assert.equal(
        approvalStatus(live, { ...approval, detail: null, decision }, false),
        decision,
      )
      assert.equal(approvalStatus(live, { ...approval, decision }, true), decision)
    }
  }
  setLocale('zh-CN')
  assert.deepEqual(
    ['command', 'file_change', 'approve_once', 'deny', 'sent', 'closed'].map(
      (key) => translate(`approval.${key}`),
    ),
    ['执行命令', '修改文件', '批准一次', '拒绝', '已提交决定', '请求已关闭'],
  )
  setLocale('en')
  assert.deepEqual(
    ['command', 'file_change', 'approve_once', 'deny', 'sent', 'closed'].map(
      (key) => translate(`approval.${key}`),
    ),
    ['Run command', 'Change files', 'Approve once', 'Deny', 'Decision sent', 'Request closed'],
  )
})

test('topology uses the same Lucide Bot for configured and historical Agent presets', () => {
  const icon = renderToStaticMarkup(createElement(PresetIcon))
  assert.match(icon, /class="lucide lucide-bot topology-preset-icon"/)
  assert.match(icon, /width="20" height="20"/)
  for (const [name, configured] of [
    ['架构师', true],
    ['Worker', true],
    ['评审', false],
    ['Custom Agent', false],
  ]) {
    const participant = {
      kind: 'preset',
      name,
      cliId: 'codex',
      preset: configured ? { name } : undefined,
    }
    assert.equal(
      renderToStaticMarkup(createElement(ParticipantLogo, { participant })),
      icon,
    )
  }
})

test('R01–R20 preserve caller identity and execution states', () => {
  const records = Array.from({ length: 7 }, (_, index) => ({
    ...task,
    id: String(index),
    caller: 'Client ' + index,
    parent_task_id: null,
    agent_id: 'worker',
  }))
  records[0].handoff = { source_cli_id: 'claude', source_agent_id: 'author' }
  records[1].state = 'waiting_input'
  records[2].state = 'queued'
  const graph = topologyGraph(records, null, [], [])
  const { placements } = placeParticipants([...graph.participants.values()])
  const callerY = [...placements]
    .filter(([id]) => id.startsWith('caller:'))
    .map(
      ([, node]) =>
        node.position.clone().project(
          (() => {
            const camera = new PerspectiveCamera(cameraFov, 1000 / 660)
            camera.position.copy(viewDirection).multiplyScalar(18)
            camera.lookAt(0, 0, 0)
            camera.updateMatrixWorld()
            return camera
          })(),
        ).y,
    )
  assert.equal(callerY.length, 7)
  assert.ok(
    callerY
      .slice(1)
      .every(
        (y, index) =>
          Math.abs(y - callerY[index] - (callerY[1] - callerY[0])) < 1e-10,
      ),
  )
  for (const record of records)
    assert.equal(
      graph.runs.get(record.id).callerId,
      callerParticipant(record.caller).id,
    )
  const layer = { records, verifying: new Set(), motion: new Map() }
  const states = executionStates(graph, layer, new Set(['1']))
  assert.equal(states.get('preset:worker'), 'approval')
  for (const id of [
    'preset:author',
    'provider:codex',
    'provider:claude',
    'caller:other',
  ])
    assert.equal(states.has(id), false)
  assert.equal(
    executionStates(graph, layer, new Set()).get('preset:worker'),
    'waiting',
  )
  const verifying = { ...layer, verifying: new Set(['1']) }
  assert.equal(
    executionStates(graph, verifying, new Set(['1'])).get('preset:worker'),
    'running',
  )
})

test('G01–G18 orbit stays in a screen ellipse and endpoints clip to silhouettes', () => {
  assert.equal(presetOrbitPeriod, 36000)
  assert.ok(Math.abs(presetOrbitStart - (7 * Math.PI) / 6) < 1e-12)
  const present = new Set(['dispatch', 'resume', 'handoff'])
  assert.deepEqual(
    [...present].map((relation) => laneOffset(relation, present)),
    [-16, 0, 16],
  )
  assert.deepEqual(
    ['dispatch', 'resume'].map((relation) =>
      laneOffset(relation, new Set(['dispatch', 'resume'])),
    ),
    [-8, 8],
  )
  assert.deepEqual(
    [0, 0.5, 1].map((t) => pathOffset(t, 16)),
    [0, 16, 0],
  )
  const camera = new PerspectiveCamera(cameraFov, 900 / 650)
  camera.position.copy(viewDirection).multiplyScalar(18)
  camera.lookAt(0, 0, 0)
  camera.updateMatrixWorld()
  const project = (point) => {
    const p = point.clone().project(camera)
    return { x: (p.x + 1) * 450, y: (1 - p.y) * 325 }
  }
  const center = { x: 550, y: 300 }
  const axes = orbitAxes(28, 85, 10)
  const orbit = (angle) =>
    orbitPoint(
      center,
      axes,
      angle,
      0.4,
      camera,
      900,
      650,
      new Raycaster(),
      new Vector3(),
    )
  assert.ok(2 * axes.b * Math.sin(Math.PI / 10) >= 52)
  for (const angle of [0, Math.PI / 2, Math.PI, presetOrbitStart]) {
    const world = orbit(angle)
    const { x, y } = project(world)
    assert.ok(Math.abs(world.y - 0.4) < 1e-10)
    assert.ok(
      Math.abs(
        ((x - center.x) / axes.a) ** 2 + ((y - center.y) / axes.b) ** 2 - 1,
      ) < 1e-10,
    )
  }
  const icon = agentOutline({ x: 100, y: 100 })
  assert.equal(icon({ x: 109.5, y: 100 }), 0)
  assert.equal(icon({ x: 100, y: 90.5 }), 0)
  assert.ok(icon({ x: 109.5, y: 109.5 }) > 0)
  const diagonal = 6.5 + 3 / Math.sqrt(2)
  assert.ok(Math.abs(icon({ x: 100 + diagonal, y: 100 + diagonal })) < 1e-10)
  const body = projectedOutline([
    { x: 0, y: 75 },
    { x: 40, y: 75 },
    { x: 40, y: 125 },
    { x: 0, y: 125 },
  ])
  const segment = (t) => ({ x: 20 + t * 80, y: 100 })
  const clipped = clipPath(80, segment, (point) => body(point) - 0.35, icon)
  assert.ok(Math.abs(segment(clipped.from).x - 40.35) < 0.001)
  assert.ok(Math.abs(segment(clipped.to).x - 90.5) < 0.001)

  const route = {
    id: 'route',
    sourceId: 'preset:source',
    targetId: 'preset:target',
    relation: 'resume',
  }
  const source = { position: new Vector3(-3, 0, 0), radius: 0.2 }
  const target = { position: new Vector3(3, 0, 0), radius: 0.2 }
  const curve = routeCurve(route, source, target)
  const visual = new RouteVisual(
    {
      route,
      emphasis: 'normal',
      presentation: {
        primaryState: 'running',
        activeTaskIds: ['task'],
        waitingCount: 0,
      },
    },
    curve,
  )
  const sourceOutline = agentOutline(project(source.position))
  const targetOutline = agentOutline(project(target.position))
  const obstacle = agentOutline(visualAnchor(curve, project))
  visual.project(
    camera,
    900,
    650,
    sourceOutline,
    targetOutline,
    [obstacle],
    0,
    1,
    16,
  )
  assert.ok(Math.abs(sourceOutline(visual.anchor(0).point)) < 0.001)
  const endpoint = visual.anchor(1).point
  assert.ok(Math.abs(targetOutline(endpoint)) < 0.001)
  assert.ok(obstacle(visual.anchor(0.5).point) > 2)
  const firstLane = visual.anchor(0.5).point
  visual.project(
    camera,
    900,
    650,
    sourceOutline,
    targetOutline,
    [obstacle],
    0,
    1,
    16,
  )
  assert.deepEqual(visual.anchor(0.5).point, firstLane)
  visual.render(0, 0, false, palettes.light)
  const [ribbon, markers] = visual.group.children
  const arrow = markers.geometry.attributes.center
  assert.ok(Math.abs(arrow.getX(0) - endpoint.x) < 0.001)
  assert.ok(Math.abs(arrow.getY(0) - endpoint.y) < 0.001)
  assert.equal(markers.geometry.attributes.style.getX(6), 6)
  assert.equal(
    ribbon.material.uniforms.bodyColor.value.getHexString(),
    '4f5e99',
  )
  visual.dispose()
})

function visualAnchor(curve, project) {
  return project(curve.getPoint(0.5, new Vector3()))
}

test('a full Agent orbit keeps the rendered curve and its badge continuous across detour changes', () => {
  const width = 900
  const height = 650
  const camera = new PerspectiveCamera(cameraFov, width / height)
  camera.position.copy(viewDirection).multiplyScalar(18)
  camera.lookAt(0, 0, 0)
  camera.updateMatrixWorld()
  const ray = new Raycaster()
  const worldAt = (center, axes, angle, y) =>
    orbitPoint(center, axes, angle, y, camera, width, height, ray, new Vector3())
  const project = (point) => {
    const p = point.clone().project(camera)
    return { x: ((p.x + 1) * width) / 2, y: ((1 - p.y) * height) / 2 }
  }
  const outline = (center, horizontal, vertical) => projectedOutline(
    Array.from({ length: 16 }, (_, index) => ({
      x: center.x + horizontal * Math.cos(index * Math.PI / 8),
      y: center.y + vertical * Math.sin(index * Math.PI / 8),
    })),
  )
  const parent = { x: 490, y: 320 }
  const caller = { x: 240, y: 335 }
  const axes = orbitAxes(30, 65, 3)
  const orbit = { angle: presetOrbitStart, speed: 1 }
  const source = { position: worldAt(caller, { a: 0, b: 0 }, 0, 0), radius: 0.48 }
  const placeTarget = () => ({ position: worldAt(parent, axes, orbit.angle, 0.45), radius: 0.2 })
  const callerOutline = outline(caller, 25, 21)
  const obstacles = [outline(parent, 38, 38)]
  const route = { id: 'orbiting', sourceId: 'caller:test', targetId: 'preset:worker', relation: 'resume' }
  const model = { route, presentation: { primaryState: 'running' }, emphasis: 'normal' }
  const visual = new RouteVisual(model, routeCurve(route, source, placeTarget()))
  const direct = new RouteVisual(model, routeCurve(route, source, placeTarget()))
  const badge = {
    dataset: { topologyAnchor: route.id },
    offsetWidth: 60,
    offsetHeight: 20,
    style: {},
    classList: { contains: () => false },
  }
  const stage = { clientWidth: width, clientHeight: height, querySelectorAll: () => [badge] }
  const routes = new Map([[route.id, visual]])
  const slots = new Map()
  const delta = 16
  const distance = (a, b) => Math.hypot(a.x - b.x, a.y - b.y)
  let previous
  let crossings = 0
  let largestOrbitStep = 0
  let largestCurveStep = 0
  let largestBadgeStep = 0
  let largestDetour = 0
  for (let time = 0; time <= presetOrbitPeriod; time += delta) {
    const target = placeTarget()
    const center = project(target.position)
    const weight = routeDetourWeight(parent.y, center.y)
    const targetOutline = agentOutline(center)
    visual.updateEndpoints(source, target)
    visual.project(camera, width, height, callerOutline, targetOutline, obstacles, 0, weight, delta)
    direct.updateEndpoints(source, target)
    direct.project(camera, width, height, callerOutline, targetOutline, [], 0, 0, delta)
    const curve = [0.15, 0.35, 0.5, 0.65, 0.85].map((t) => visual.anchor(t).point)
    layoutLabels(stage, [], routes, 0, slots)
    assert.equal(badge.style.visibility, 'visible')
    const [, x, y] = badge.style.transform.match(/translate3d\(([-\d.]+)px, ([-\d.]+)px/)
    const current = { center, curve, badge: { x: Number(x), y: Number(y) } }
    largestDetour = Math.max(largestDetour, distance(curve[2], direct.anchor(0.5).point))
    if (previous) {
      if ((center.y < parent.y) !== (previous.center.y < parent.y)) crossings++
      largestOrbitStep = Math.max(largestOrbitStep, distance(center, previous.center))
      largestCurveStep = Math.max(largestCurveStep, ...curve.map((point, index) =>
        distance(point, previous.curve[index]),
      ))
      largestBadgeStep = Math.max(largestBadgeStep, distance(current.badge, previous.badge))
    }
    previous = current
    advanceOrbit(orbit, delta, false)
  }
  assert.equal(crossings, 2)
  assert.ok(largestOrbitStep > 0.2 && largestOrbitStep < 0.3, `Agent step: ${largestOrbitStep}px`)
  assert.ok(largestDetour > 12, `detour: ${largestDetour}px`)
  assert.ok(largestCurveStep < 2, `curve step: ${largestCurveStep}px`)
  assert.ok(largestBadgeStep < 2, `badge step: ${largestBadgeStep}px`)
  visual.dispose()
  direct.dispose()
})

test('native resume launch and input unpause have independent timing', () => {
  const resumed = round(2, { parent_task_id: 'first' })
  const start = motionForTask(resumed, undefined, {}, 100, true).transition
  const unpause = motionForTask(
    resumed,
    { ...resumed, state: 'waiting_input' },
    {},
    100,
    true,
  ).transition
  const dequeued = motionForTask(
    resumed,
    { ...resumed, state: 'queued' },
    {},
    100,
    true,
  ).transition
  assert.equal(start.kind, 'resumeStart')
  assert.equal(dequeued.kind, 'resumeStart')
  assert.equal(unpause.kind, 'unpause')
  assert.equal(transitionProgress(start, 400), 0.5)
  assert.equal(transitionProgress(start, 700), 1)
  assert.equal(transitionProgress(unpause, 310), 0.5)
  assert.equal(transitionProgress(unpause, 520), 1)
})

function echoRoute(id, relation, camera, target = new Vector3(3, 0.55, 0), targetId = `preset:${id}`) {
  const route = { id, sourceId: 'caller:test', targetId, relation }
  const source = { position: new Vector3(-4, 0, 0), radius: 0.5 }
  const agent = { position: target, radius: 0.15 }
  const visual = new RouteVisual(
    { route, presentation: { primaryState: 'running', activeTaskIds: ['active'] }, emphasis: 'normal' },
    routeCurve(route, source, agent),
  )
  const project = () => {
    camera.updateMatrixWorld()
    const outline = (position) => {
      const p = position.clone().project(camera)
      return agentOutline({ x: 450 * (p.x + 1), y: 325 * (1 - p.y) })
    }
    visual.updateEndpoints(source, agent)
    visual.project(camera, 900, 650, outline(source.position), outline(target), [], 0, 0, 16)
  }
  project()
  return { visual, project, head: visual.group.children[0].material.uniforms }
}

function echoCamera() {
  const camera = new PerspectiveCamera(cameraFov, 900 / 650)
  camera.position.copy(viewDirection).multiplyScalar(18)
  camera.lookAt(0, 0, 0)
  return camera
}

test('echo follows the rendered leading head at arrival, including launch and unpause', () => {
  const camera = echoCamera()
  for (const [relation, kind, duration, firstArrival] of [
    ['dispatch', 'dispatch', 780, undefined],
    ['handoff', 'handoff', 1100, 946],
    ['resume', 'resumeStart', 600, 516],
    ['resume', 'unpause', 420, 420],
  ]) {
    const { visual, project, head } = echoRoute(kind, relation, camera)
    visual.model.presentation.transition = { kind, at: 0 }
    const draw = (age) => visual.render(age, age, false, palettes.light).echo
    if (firstArrival !== undefined) {
      assert.equal(draw(firstArrival - 0.1), undefined)
      assert.ok(draw(firstArrival + 0.1).agentWave > 0)
      assert.ok(Math.abs(head.pathLength.value - head.headOne.value) < 0.1)
      assert.equal(draw(firstArrival + 219).rim, 0)
      assert.ok(draw(firstArrival + 221).rimWave > 0)
    } else {
      assert.equal(draw(duration), undefined)
      assert.equal(draw(duration + visual.travelSpan - 0.1), undefined)
    }
    const periodicArrival = kind === 'unpause'
      ? duration + visual.cycle
      : duration + visual.travelSpan
    assert.equal(draw(periodicArrival - 0.1), undefined)
    const arrival = draw(periodicArrival + 0.1)
    assert.ok(arrival.halo > 0)
    assert.equal(arrival.tint, palettes.light[relation])
    assert.ok(Math.abs(head.pathLength.value - head.headOne.value) < 0.1)
    if (relation === 'resume') assert.equal(head.headOne.value - head.headTwo.value, 14)
    const originalLength = head.pathLength.value
    camera.position.multiplyScalar(1.06)
    project()
    assert.deepEqual(draw(periodicArrival + 0.1), arrival)
    assert.notEqual(head.pathLength.value, originalLength)
    assert.equal(draw(periodicArrival + 219).rim, 0)
    assert.ok(draw(periodicArrival + 221).rimWave > 0)
    assert.equal(draw(periodicArrival + 421).agentWave, 0)
    assert.equal(draw(periodicArrival + 671), undefined)
    assert.ok(draw(periodicArrival + visual.cycle + 0.1).halo > 0)
    visual.dispose()
  }
})

test('parallel Agent echoes keep independent phase, live rim bearing and disposable meshes', () => {
  const camera = echoCamera()
  const body = new Group()
  body.rotation.x = 0.15
  const left = new Vector3(-2, 0.55, 1)
  const right = new Vector3(3, 0.55, -0.6)
  const a = echoRoute('worker', 'dispatch', camera, left)
  const b = echoRoute('architect', 'handoff', camera, right)
  const firstHit = (visual) => visual.travelSpan + 8 * visual.cycle - visual.phase
  const aHit = firstHit(a.visual)
  const bHit = firstHit(b.visual)
  assert.notEqual(aHit, bHit)
  const draw = (visual, time, reduced = false) => visual.render(time, time, reduced, palettes.dark).echo
  const early = draw(a.visual, aHit + 1)
  assert.ok(early.halo > 0)
  assert.notDeepEqual(draw(b.visual, aHit + 1), { ...early, tint: palettes.dark.handoff })
  const frameA = draw(a.visual, aHit + 240)
  const frameB = draw(b.visual, bHit + 240)
  a.visual.syncEcho(frameA, left, body, camera)
  b.visual.syncEcho(frameB, right, body, camera)
  const [agentA, rimA] = a.visual.group.children.slice(2)
  const [, rimB] = b.visual.group.children.slice(2)
  const aUniforms = rimA.material.uniforms
  const bUniforms = rimB.material.uniforms
  assert.ok(rimA.visible && rimB.visible)
  assert.notEqual(rimA.material, rimB.material)
  assert.ok(aUniforms.bearing.value.x < 0 && bUniforms.bearing.value.x > 0)
  assert.equal(aUniforms.tint.value.getHexString(), palettes.dark.dispatch.slice(1).toLowerCase())
  assert.equal(bUniforms.tint.value.getHexString(), palettes.dark.handoff.slice(1).toLowerCase())
  const before = aUniforms.bearing.value.clone()
  left.set(1, 0.55, 2)
  a.visual.syncEcho(frameA, left, body, camera)
  assert.ok(aUniforms.bearing.value.x > 0)
  assert.notDeepEqual(aUniforms.bearing.value, before)
  assert.ok(bUniforms.bearing.value.x > 0)

  a.visual.model.emphasis = 'muted'
  const quiet = draw(a.visual, aHit + 245, true)
  assert.equal(quiet.opacity, 0.29)
  assert.ok(quiet.rim > 0)
  assert.equal(quiet.agentWave, 0)
  assert.equal(quiet.rimWave, 0)
  assert.equal(quiet.halo, 0)
  assert.deepEqual(draw(a.visual, aHit + 1900, true), quiet)
  a.visual.syncEcho(quiet, left, body, camera)
  assert.equal(agentA.visible, false)
  assert.equal(aUniforms.wave.value, 0)
  assert.equal(aUniforms.opacity.value, 0.29)
  a.visual.syncEcho(undefined, left, body, camera)
  assert.equal(rimA.visible, false)

  const disposed = new Set()
  for (const resource of [agentA.material, rimA.material, rimA.geometry])
    resource.addEventListener('dispose', () => disposed.add(resource))
  a.visual.dispose()
  assert.equal(disposed.size, 3)
  assert.equal(agentA.parent, null)
  assert.equal(rimA.parent, null)
  b.visual.dispose()
})

test('echo is gated by an executing preset route and suppressed while scrubbing', () => {
  const camera = echoCamera()
  const { visual } = echoRoute('gated', 'dispatch', camera)
  const time = visual.travelSpan + visual.cycle - visual.phase + 10
  const draw = (reduced, preference) => visual.render(time, time, reduced, palettes.light, 16, preference).echo
  for (const state of ['queued', 'waiting', 'cancelling', 'verifying', 'failed', 'succeeded', 'interrupted', 'cancelled']) {
    visual.model.presentation.primaryState = state
    assert.equal(draw(false, false), undefined)
    assert.equal(draw(true, true), undefined)
  }
  visual.model.presentation.primaryState = 'starting'
  assert.ok(draw(false, false).agentWave > 0)
  assert.equal(draw(true, false), undefined)
  const { visual: provider } = echoRoute('provider', 'dispatch', camera, undefined, 'provider:codex')
  assert.equal(provider.render(time, time, true, palettes.light).echo, undefined)
  provider.dispose()
  visual.dispose()
})

test('stream phase and echo stay continuous when active tasks aggregate 1 -> 2 -> 1', () => {
  const camera = echoCamera()
  const { visual } = echoRoute('aggregate', 'dispatch', camera)
  const head = visual.material.uniforms
  visual.model.presentation.transition = { kind: 'dispatch', at: 0 }
  visual.model.presentation.activeTaskIds = ['a']
  const single = visual.render(854, 854, false, palettes.light)
  const headSingle = head.headOne.value / head.pathLength.value
  assert.equal(single.echo, undefined)

  visual.model.presentation.activeTaskIds = ['a', 'b']
  const doubled = visual.render(870, 870, false, palettes.light)
  const headDoubled = head.headOne.value / head.pathLength.value
  assert.equal(doubled.echo, undefined)
  assert.ok(Math.abs(headDoubled - headSingle) < 0.05)

  visual.model.presentation.activeTaskIds = ['b']
  const resumed = visual.render(886, 886, false, palettes.light)
  const headResumed = head.headOne.value / head.pathLength.value
  assert.equal(resumed.echo, undefined)
  assert.ok(Math.abs(headResumed - headDoubled) < 0.05)
  visual.dispose()
})

test('session turn lookup uses the latest count, paginates older turns and discards stale pages', async () => {
  const session = { id: 'session', latest_task_id: '25', task_count: 25 }
  const requests = []
  const fetchPage = async (request) => {
    requests.push(request)
    return request.cursor
      ? { session, tasks: [{ id: '21' }, { id: '22' }], next_cursor: null }
      : {
          session,
          tasks: Array.from({ length: 20 }, (_, index) => ({
            id: String(index + 1),
          })),
          next_cursor: '20',
        }
  }
  assert.equal(await findSessionTurn('session', '25', fetchPage), 25)
  assert.equal(requests.length, 1)
  assert.equal(await findSessionTurn('session', '22', fetchPage), 22)
  assert.deepEqual(requests.at(-1), {
    session_id: 'session',
    cursor: '20',
    limit: 20,
  })
  assert.equal(
    await findSessionTurn('session', '22', fetchPage, () => false),
    undefined,
  )
  assert.equal(requests.at(-1).cursor, null)
})

test('rehearsal shows three Agents and separates concurrent dispatch and resume lanes', () => {
  const t = (key) => key
  const time = 11100
  const sample = taskLayer(demoTimeline(time, null, t), demoEpoch + time)
  const graph = topologyGraph(sample.records, null, [], [], demoAgents(t))
  const reviewer = [...graph.routes.values()].filter(
    ({ targetId }) => targetId === 'preset:reviewer',
  )
  assert.equal(
    graph.participants.get('preset:worker').parentId,
    'provider:codex',
  )
  assert.deepEqual(
    new Set(reviewer.map(({ relation }) => relation)),
    new Set(['resume', 'dispatch']),
  )
  assert.ok(reviewer.every(({ sourceId }) => sourceId === 'caller:antigravity'))
  const resume = graph.runs.get('demo-resume').task
  const previous = demoTimeline(time, null, t).get(resume.parent_task_id).task
  assert.equal(resume.session_id, previous.session_id)
  assert.equal(resume.provider_session_id, previous.provider_session_id)
  assert.equal(resume.handoff.source_agent_id, 'architect')
})
