import {
  Color,
  DirectionalLight,
  DoubleSide,
  HemisphereLight,
  MathUtils,
  Mesh,
  MeshBasicMaterial,
  MOUSE,
  PerspectiveCamera,
  PlaneGeometry,
  PMREMGenerator,
  Raycaster,
  Scene,
  ShaderMaterial,
  TOUCH,
  Vector2,
  Vector3,
  WebGLRenderer,
} from 'three'
import { OrbitControls } from 'three/addons/controls/OrbitControls.js'
import { isPageVisible, observePageVisibility } from '@/lib/page-visibility'
import { layoutLabels } from './labels'
import {
  advanceOrbit,
  agentOutline,
  laneOffset,
  orbitAxes,
  presetOrbitStart,
  type ScreenOutline,
  cameraDistance,
  cameraFov,
  fitParticipants,
  inspectorPanTarget,
  orbitPoint,
  placeParticipants,
  routeCurve,
  routeDetourWeight,
  viewDirection,
  type NodePlacement,
  type OrbitMotion,
  type PresetOrbit,
} from './layout'
import { NodeVisual, type NodeFeedback } from './node-visual'
import { palettes, type TopologyPalette } from './palette'
import { demoDuration, demoEpoch, demoTimeAt, type DemoClock } from './motion'
import { RouteVisual, type ScreenPoint } from './route-visual'
import type {
  EdgeVisualModel,
  NodeVisualModel,
  ParticipantId,
  RunRelation,
  TopologySelection,
} from './types'

type SceneInput = {
  nodes: NodeVisualModel[]
  edges: EdgeVisualModel[]
  demoClock?: DemoClock
  scrubbing: boolean
  selection: TopologySelection
  mutedParticipants?: ReadonlySet<ParticipantId>
}

const panRadius = 9
const resetDuration = 360
const revealDuration = 260

const floorVertex = `
  varying vec2 worldXZ;
  void main() {
    vec4 world = modelMatrix * vec4(position, 1.0);
    worldXZ = world.xz;
    gl_Position = projectionMatrix * viewMatrix * world;
  }
`

const floorFragment = `
  uniform vec3 dotColor;
  uniform float dotOpacity;
  varying vec2 worldXZ;

  void main() {
    float r = length(worldXZ);
    float fade = 1.0 - smoothstep(3.5, 12.5, r);
    if (fade <= 0.001) discard;

    vec2 cell = fract(worldXZ * 0.9 + 0.5) - 0.5;
    float d = length(cell);
    float dotMask = 1.0 - smoothstep(0.022, 0.044, d);

    float alpha = dotMask * dotOpacity * fade;
    if (alpha <= 0.002) discard;
    gl_FragColor = vec4(dotColor, alpha);
    #include <colorspace_fragment>
  }
`

function createFloor() {
  const material = new ShaderMaterial({
    vertexShader: floorVertex,
    fragmentShader: floorFragment,
    transparent: true,
    depthWrite: false,
    side: DoubleSide,
    uniforms: {
      dotColor: { value: new Color('#647B92') },
      dotOpacity: { value: 0.26 },
    },
  })
  const mesh = new Mesh(new PlaneGeometry(30, 30), material)
  mesh.rotation.x = -Math.PI / 2
  mesh.position.y = -0.35
  mesh.renderOrder = -2
  return mesh
}

function reflections(renderer: WebGLRenderer) {
  const studio = new Scene()
  const panels = [
    { color: 0xfff9f0, width: 7, height: 4, position: new Vector3(-3, 7, 4) },
    { color: 0xb5e9ff, width: 5, height: 3, position: new Vector3(5, 3, -4) },
  ].map(({ width, height, position, color }) => {
    const panel = new Mesh(
      new PlaneGeometry(width, height),
      new MeshBasicMaterial({ color, toneMapped: false }),
    )
    panel.material.color.multiplyScalar(3.2)
    panel.position.copy(position)
    panel.lookAt(0, 0, 0)
    studio.add(panel)
    return panel
  })
  const generator = new PMREMGenerator(renderer)
  try {
    return generator.fromScene(studio)
  } finally {
    generator.dispose()
    for (const panel of panels) {
      panel.geometry.dispose()
      panel.material.dispose()
    }
  }
}

export class TopologyScene {
  private readonly renderer: WebGLRenderer
  private readonly scene = new Scene()
  private readonly camera = new PerspectiveCamera(cameraFov, 1, 0.1, 160)
  private readonly controls: OrbitControls
  private readonly environment: ReturnType<typeof reflections>
  private readonly floor = createFloor()
  private readonly nodes = new Map<ParticipantId, NodeVisual>()
  private readonly routes = new Map<string, RouteVisual>()
  private readonly resize: ResizeObserver
  private readonly stopVisibility: () => void
  private readonly theme: MutationObserver
  private readonly reduced = matchMedia('(prefers-reduced-motion: reduce)')
  private readonly projection = new Vector3()
  private readonly down = new Vector2()
  private palette: TopologyPalette = palettes.light
  private input?: SceneInput
  private placements = new Map<ParticipantId, NodePlacement>()
  private orbits = new Map<ParticipantId, PresetOrbit & OrbitMotion>()
  private readonly ray = new Raycaster()
  private readonly outlines = new Map<ParticipantId, ScreenOutline>()
  private readonly pulses = new Map<ParticipantId, NodeFeedback>()
  private readonly nameWidths = new Map<ParticipantId, number>()
  private readonly lanes = new Map<string, number>()
  private readonly badgeSlots = new Map<string, number>()
  private layoutKey = ''
  private width = 0
  private height = 0
  private bottomInset = 0
  private interacting = false
  private cameraAdjusted = false
  private cameraMotion?: {
    kind: 'reset' | 'reveal'
    startedAt: number
    duration: number
    fromTarget: Vector3
    fromPosition: Vector3
    target: Vector3
    position: Vector3
  }
  private revealSelection?: NonNullable<TopologySelection>
  private frame = 0
  private sceneDirty = true
  private projectRoutes = true
  private projectLabels = true
  private lastFrameTime = 0
  private dragged = false
  private hovered?: ParticipantId
  private focused?: ParticipantId

  constructor(
    private readonly stage: HTMLElement,
    private readonly select: (selection: TopologySelection) => void,
    private readonly contextLost: () => void,
    private readonly hover: (selection: TopologySelection) => void,
  ) {
    this.renderer = new WebGLRenderer({
      alpha: true,
      antialias: true,
      powerPreference: 'low-power',
    })
    try {
      this.environment = reflections(this.renderer)
    } catch (error) {
      this.renderer.dispose()
      throw error
    }
    this.scene.environment = this.environment.texture
    this.scene.environmentIntensity = this.palette.environment
    this.scene.add(this.floor)
    this.scene.add(new HemisphereLight(0xe5f3ff, 0x566472, 1.05))
    const lights = [
      [0xfff9f0, 2.2, -5, 9, 6],
      [0xb5e9ff, 1.65, 6, 4, -7],
      [0xd6e7f1, 0.42, 3, 2, 5],
    ]
    for (const [color, intensity, x, y, z] of lights) {
      const light = new DirectionalLight(color, intensity)
      light.position.set(x, y, z)
      this.scene.add(light)
    }

    const canvas = this.renderer.domElement
    canvas.className = 'topology-canvas'
    canvas.setAttribute('aria-hidden', 'true')
    this.renderer.setPixelRatio(Math.min(devicePixelRatio, 2))
    stage.prepend(canvas)
    this.camera.position.copy(viewDirection).multiplyScalar(cameraDistance)
    this.controls = new OrbitControls(this.camera, canvas)
    this.controls.enableDamping = !this.reduced.matches
    this.controls.dampingFactor = 0.085
    this.controls.enablePan = true
    this.controls.screenSpacePanning = true
    this.controls.mouseButtons = {
      LEFT: MOUSE.PAN,
      MIDDLE: MOUSE.ROTATE,
      RIGHT: MOUSE.ROTATE,
    }
    this.controls.touches = { ONE: TOUCH.PAN, TWO: TOUCH.DOLLY_ROTATE }
    this.controls.autoRotate = false
    this.controls.minDistance = cameraDistance / 1.45
    this.controls.maxDistance = cameraDistance / 0.68
    this.controls.minPolarAngle = Math.PI / 2 - MathUtils.degToRad(54)
    this.controls.maxPolarAngle = Math.PI / 2 - MathUtils.degToRad(24)
    this.controls.minAzimuthAngle = -MathUtils.degToRad(28)
    this.controls.maxAzimuthAngle = MathUtils.degToRad(28)
    this.controls.addEventListener('change', this.cameraChanged)
    this.controls.addEventListener('start', this.interactionStarted)
    this.controls.addEventListener('end', this.interactionEnded)
    this.reduced.addEventListener('change', this.onMotionPreference)
    canvas.addEventListener('pointerdown', this.configurePointer, true)
    canvas.addEventListener('pointerdown', this.onPointerDown)
    canvas.addEventListener('pointermove', this.onPointerMove)
    canvas.addEventListener('pointerout', this.onPointerOut)
    canvas.addEventListener('click', this.onClick)
    canvas.addEventListener('webglcontextlost', this.handleContextLoss)
    this.resize = new ResizeObserver(this.measure)
    this.resize.observe(stage)
    this.theme = new MutationObserver(this.applyTheme)
    this.theme.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ['data-theme'],
    })
    this.stopVisibility = observePageVisibility((visible) => {
      if (visible) this.invalidate()
      else {
        cancelAnimationFrame(this.frame)
        this.frame = 0
        this.lastFrameTime = 0
      }
    })
    this.applyTheme()
    this.measure()
  }

  sync(input: SceneInput) {
    const changedMode = !!this.input?.demoClock !== !!input.demoClock
    if (
      input.selection?.kind !== this.input?.selection?.kind ||
      input.selection?.id !== this.input?.selection?.id
    ) {
      if (this.cameraMotion?.kind === 'reveal')
        this.cameraMotion = undefined
      this.revealSelection = input.selection ?? undefined
    }
    this.input = input
    if (changedMode) this.updateViewport()
    this.nameWidths.clear()
    for (const label of this.stage.querySelectorAll<HTMLElement>(
      '.topology-node-name, .topology-preset-button',
    )) {
      const id = label.dataset.topologyAnchor?.replace(
        /^icon:/,
        '',
      ) as ParticipantId
      this.nameWidths.set(id, label.offsetWidth)
    }
    const changedLayout = this.syncGeometry()
    if (changedMode || changedLayout) this.fitCamera()
    this.invalidate()
  }

  private syncGeometry() {
    if (!this.input || !this.width || !this.height) return
    const { nodes, edges } = this.input
    const key = JSON.stringify(
      nodes.map(({ participant }) => [participant.id, participant.parentId]),
    )
    const changed = key !== this.layoutKey
    if (changed) {
      this.layoutKey = key
      const { placements, orbits } = placeParticipants(
        nodes.map(({ participant }) => participant),
      )
      this.placements = placements
      this.orbits = new Map(
        [...orbits].map(([id, orbit]) => {
          const previous = this.orbits.get(id)
          return [
            id,
            {
              ...orbit,
              ...(previous
                ? {
                    angle: previous.angle,
                    speed: previous.speed,
                    elapsed: previous.elapsed,
                    initialSpeed: previous.initialSpeed,
                    paused: previous.paused,
                  }
                : {
                    angle: presetOrbitStart,
                    speed: this.reduced.matches ? 0 : 1,
                  }),
            },
          ]
        }),
      )
      this.projectRoutes = true
    }

    for (const [id, visual] of this.nodes) {
      if (this.placements.has(id)) continue
      visual.dispose()
      this.nodes.delete(id)
    }
    for (const model of nodes) {
      if (model.participant.kind === 'preset') continue
      const id = model.participant.id
      const placement = this.placements.get(id)
      if (!placement) continue
      const visual = this.nodes.get(id) ?? new NodeVisual(model)
      if (!this.nodes.has(id)) {
        this.nodes.set(id, visual)
        this.scene.add(visual.group)
      }
      Object.assign(visual.model, model)
      visual.group.position.copy(placement.position)
      visual.group.scale.setScalar(placement.radius)
    }

    const ids = new Set(edges.map(({ route }) => route.id))
    const pairs = new Map<string, Set<RunRelation>>()
    const keyFor = (source: ParticipantId, target: ParticipantId) =>
      JSON.stringify([source, target])
    for (const { route } of edges) {
      const key = keyFor(route.sourceId, route.targetId)
      const relations = pairs.get(key) ?? new Set()
      relations.add(route.relation)
      pairs.set(key, relations)
    }
    for (const { route } of edges) {
      const lane = laneOffset(
        route.relation,
        pairs.get(keyFor(route.sourceId, route.targetId))!,
      )
      if (this.lanes.get(route.id) !== lane) this.projectRoutes = true
      this.lanes.set(route.id, lane)
    }
    for (const [id, visual] of this.routes) {
      if (ids.has(id)) continue
      visual.dispose()
      this.routes.delete(id)
      this.lanes.delete(id)
    }
    for (const model of edges) {
      const { id, sourceId, targetId } = model.route
      const source = this.placements.get(sourceId)
      const target = this.placements.get(targetId)
      if (!source || !target) continue
      const existing = this.routes.get(id)
      if (existing) {
        existing.model = model
        if (changed) existing.updateEndpoints(source, target)
        continue
      }
      const visual = new RouteVisual(
        model,
        routeCurve(model.route, source, target),
      )
      this.routes.set(id, visual)
      this.scene.add(visual.group)
      this.projectRoutes = true
    }
    return changed
  }

  private placeOrbitMembers(
    id: ParticipantId,
    orbit: PresetOrbit & OrbitMotion,
    radius: number,
  ) {
    const parent = this.placements.get(id)
    if (!parent) return
    const center = this.project(parent.position)
    const planeY = parent.position.y + parent.radius * 0.65
    const axes = orbitAxes(
      radius,
      this.nameWidths.get(id) ?? 0,
      orbit.members.length,
    )
    orbit.members.forEach((member, index) => {
      const placement = this.placements.get(member)
      if (placement)
        orbitPoint(
          center,
          axes,
          orbit.angle + (index * Math.PI * 2) / orbit.members.length,
          planeY,
          this.camera,
          this.width,
          this.height,
          this.ray,
          placement.position,
        )
    })
  }

  private advanceOrbits(
    delta: number,
    playing: boolean,
    radii: ReadonlyMap<ParticipantId, number>,
  ) {
    let moving = false
    const selectedAgent = this.input?.nodes.find(
      ({ participant, selected }) => selected && participant.kind === 'preset',
    )?.participant.id
    for (const [id, orbit] of this.orbits) {
      const holds = (member: ParticipantId) =>
        member === this.hovered ||
        member === this.focused ||
        member === selectedAgent
      const paused =
        !playing ||
        this.input?.scrubbing ||
        id === this.hovered ||
        orbit.members.some(holds)
      const previous = orbit.angle
      if (!this.reduced.matches)
        moving = advanceOrbit(orbit, delta, !!paused) || moving
      if (previous !== orbit.angle || this.projectRoutes) {
        this.placeOrbitMembers(id, orbit, radii.get(id) ?? 18)
        this.projectRoutes = true
      }
    }
    return moving
  }

  reset = () => {
    this.revealSelection = undefined
    this.fitCamera(true)
  }

  private fitCamera(reset = false) {
    if (!this.width || !this.height) return
    const margins = new Map<NodePlacement, { x: number; y: number }>()
    const fixedNodes: NodePlacement[] = []
    for (const [id, node] of this.placements)
      if (!id.startsWith('preset:')) fixedNodes.push(node)
    for (const [id, orbit] of this.orbits) {
      const parent = this.placements.get(id)
      if (!parent) continue
      const axes = orbitAxes(
        20,
        this.nameWidths.get(id) ?? 0,
        orbit.members.length,
      )
      margins.set(parent, { x: axes.a + 22, y: axes.b + 38 })
    }
    const { center, distance } = fitParticipants(
      fixedNodes,
      this.width,
      this.height,
      this.bottomInset,
      margins,
    )
    this.controls.cursor.copy(center)
    this.controls.maxTargetRadius = panRadius
    if (!reset && this.cameraAdjusted) return

    this.cameraAdjusted = false
    const animated =
      !this.reduced.matches && (reset || this.cameraMotion !== undefined)
    const fromTarget = this.controls.target.clone()
    const fromPosition = this.camera.position.clone()
    const position = center.clone().addScaledVector(viewDirection, distance)
    const damping = this.controls.enableDamping
    this.controls.enableDamping = false
    this.controls.update()
    this.controls.minDistance = distance / 1.7
    this.controls.maxDistance = distance * 1.8
    this.camera.far = Math.max(160, distance * 4)
    this.camera.updateProjectionMatrix()
    this.controls.target.copy(animated ? fromTarget : center)
    this.camera.position.copy(animated ? fromPosition : position)
    this.controls.update()
    this.controls.enableDamping = damping
    this.cameraMotion = animated
      ? {
          kind: 'reset',
          startedAt: performance.now(),
          duration: resetDuration,
          fromTarget,
          fromPosition,
          target: center,
          position,
        }
      : undefined
    this.cameraChanged()
  }

  private advanceCameraMotion(time: number) {
    const motion = this.cameraMotion
    if (!motion) return false
    const progress = this.reduced.matches
      ? 1
      : MathUtils.smoothstep(time - motion.startedAt, 0, motion.duration)
    this.controls.target.lerpVectors(motion.fromTarget, motion.target, progress)
    this.camera.position.lerpVectors(
      motion.fromPosition,
      motion.position,
      progress,
    )
    if (progress === 1) this.cameraMotion = undefined
    this.cameraChanged()
    return true
  }

  private revealInspectorSelection(time: number) {
    const selection = this.revealSelection
    this.revealSelection = undefined
    if (!selection || this.interacting) return false
    const panel = this.stage.parentElement?.querySelector('.topology-inspector')
    if (!panel) return false
    const route =
      selection.kind === 'route'
        ? this.routes.get(selection.id)?.model.route
        : undefined
    const ids =
      selection.kind === 'participant'
        ? [selection.id]
        : route
          ? [route.sourceId, route.targetId]
          : []
    if (!ids.length) return false
    const stage = this.stage.getBoundingClientRect()
    const bounds = panel.getBoundingClientRect()
    const left = stage.left + this.stage.clientLeft
    const top = stage.top + this.stage.clientTop
    const anchors = this.anchors().flatMap(({ id, radius }) => {
      if (!ids.includes(id)) return []
      const placement = this.placements.get(id)
      if (!placement) return []
      const node = this.nodes.get(id)
      const parent = this.input?.nodes.find(
        ({ participant }) => participant.id === id,
      )?.participant.parentId
      const nameWidth = this.nameWidths.get(id) ?? 0
      return [
        {
          position: node
            ? node.body.localToWorld(new Vector3(0, node.top, 0))
            : placement.position,
          depthPosition: parent
            ? this.placements.get(parent)?.position
            : undefined,
          halfWidth: Math.max(radius * 1.12, nameWidth / 2, 16) + 4,
          halfHeight: Math.max(radius, 16) + 18,
        },
      ]
    })
    const target = inspectorPanTarget(
      this.camera,
      { width: this.width, height: this.height },
      {
        left: bounds.left - left,
        top: bounds.top - top,
        bottom: bounds.bottom - top,
      },
      anchors,
      this.controls.target,
      this.controls.cursor,
      this.controls.maxTargetRadius,
    )
    if (!target) return false
    const fromTarget = this.controls.target.clone()
    const fromPosition = this.camera.position.clone()
    const damping = this.controls.enableDamping
    this.controls.enableDamping = false
    this.controls.update()
    this.controls.target.copy(fromTarget)
    this.camera.position.copy(fromPosition)
    this.controls.update()
    this.controls.enableDamping = damping
    this.cameraAdjusted = true
    this.cameraMotion = {
      kind: 'reveal',
      startedAt: time,
      duration: revealDuration,
      fromTarget,
      fromPosition,
      target,
      position: fromPosition.clone().add(target).sub(fromTarget),
    }
    return true
  }

  private updateViewport() {
    if (!this.width || !this.height) return
    const playback =
      this.stage.parentElement?.querySelector('.topology-playback')
    this.bottomInset = playback
      ? Math.min(
          this.height / 2,
          this.stage.getBoundingClientRect().bottom -
            playback.getBoundingClientRect().top +
            8,
        )
      : 0
    this.camera.aspect = this.width / this.height
    this.camera.setViewOffset(
      this.width,
      this.height,
      0,
      this.bottomInset / 2,
      this.width,
      this.height,
    )
    this.cameraChanged()
  }

  private measure = () => {
    const width = this.stage.clientWidth
    const height = this.stage.clientHeight
    if (width && height && (width !== this.width || height !== this.height)) {
      this.width = width
      this.height = height
      this.renderer.setPixelRatio(Math.min(devicePixelRatio, 2))
      this.renderer.setSize(width, height)
      this.updateViewport()
      this.syncGeometry()
      this.fitCamera()
    }
  }

  private applyTheme = () => {
    const dark = document.documentElement.dataset.theme === 'dark'
    this.palette = palettes[dark ? 'dark' : 'light']
    this.scene.environmentIntensity = this.palette.environment
    this.floor.material.uniforms.dotColor.value.set(this.palette.floorDot)
    this.floor.material.uniforms.dotOpacity.value = this.palette.floorOpacity
    this.invalidate()
  }

  private onMotionPreference = () => {
    this.controls.enableDamping = !this.reduced.matches
    if (this.reduced.matches)
      for (const orbit of this.orbits.values()) {
        orbit.speed = 0
        orbit.paused = undefined
      }
    this.invalidate()
  }

  private interactionStarted = () => {
    this.interacting = true
    this.revealSelection = undefined
    if (this.cameraMotion) {
      this.cameraMotion = undefined
      this.cameraAdjusted = true
    }
    this.invalidate()
  }

  private interactionEnded = () => {
    this.interacting = false
    this.invalidate()
  }

  private cameraChanged = () => {
    if (this.interacting) this.cameraAdjusted = true
    this.projectRoutes = true
    this.invalidate()
  }

  private invalidate = () => {
    this.sceneDirty = true
    this.projectLabels = true
    this.schedule()
  }

  private schedule() {
    if (!this.frame && this.width && isPageVisible())
      this.frame = requestAnimationFrame(this.render)
  }

  private project = (
    point: Vector3,
    output: ScreenPoint = { x: 0, y: 0, visible: false },
  ) => {
    const p = this.projection.copy(point).project(this.camera)
    output.x = ((p.x + 1) * this.width) / 2
    output.y = ((1 - p.y) * this.height) / 2
    output.visible =
      Math.abs(p.x) <= 1 && Math.abs(p.y) <= 1 && Math.abs(p.z) <= 1
    return output
  }

  private anchors() {
    return [...this.placements].flatMap(([id, placement]) => {
      if (id.startsWith('preset:')) {
        const center = this.project(placement.position)
        return [{ id, center, rest: center, radius: 10 }]
      }
      const node = this.nodes.get(id)
      if (!node) return []
      const centerWorld = node.body.localToWorld(new Vector3(0, node.top, 0))
      const center = this.project(centerWorld)
      centerWorld.y -= node.body.position.y * node.group.scale.y
      const rest = this.project(centerWorld)
      const edgeWorld = node.body.localToWorld(new Vector3(1, node.top, 0))
      edgeWorld.y -= node.body.position.y * node.group.scale.y
      const edge = this.project(edgeWorld)
      return [
        {
          id,
          center,
          rest,
          radius: Math.hypot(edge.x - rest.x, edge.y - rest.y),
        },
      ]
    })
  }

  private render = (time: number) => {
    if (!isPageVisible()) {
      this.frame = 0
      return
    }
    const clock = this.input?.demoClock
    const streamTime = clock ? demoTimeAt(clock, time) : time
    const now = clock ? demoEpoch + streamTime : Date.now()
    const scrubbing = this.input?.scrubbing ?? false
    const steady = this.reduced.matches || scrubbing
    const playing =
      !clock || (clock.startedAt !== undefined && streamTime < demoDuration)
    const elapsed = this.lastFrameTime ? time - this.lastFrameTime : 16
    const delta = Math.min(40, elapsed)
    this.lastFrameTime = time
    const resetting = this.advanceCameraMotion(time)
    let animate = this.controls.update() || resetting
    let drawScene = this.sceneDirty || animate || this.routes.size > 0
    this.sceneDirty = false
    this.camera.updateMatrixWorld()
    const updateOutlines = this.projectRoutes
    const radii = new Map<ParticipantId, number>()
    const yaw = this.controls.getAzimuthalAngle()
    for (const [id, node] of this.nodes) {
      const placement = this.placements.get(id)
      if (!placement) continue
      node.body.rotation.order = 'YXZ'
      node.body.rotation.y = yaw
      node.shadow.rotation.y = yaw
      const viewDepth = -this.projection
        .copy(placement.position)
        .applyMatrix4(this.camera.matrixWorldInverse).z
      const radius =
        (placement.radius * this.height) /
        (2 * viewDepth * Math.tan(MathUtils.degToRad(this.camera.fov / 2)))
      radii.set(id, radius)
      const previousLift = node.body.position.y
      const moving = node.render(
        streamTime,
        delta,
        radius,
        this.palette,
        id === this.hovered,
        steady,
        this.pulses.get(id),
        this.input?.mutedParticipants?.has(id),
        elapsed,
        this.reduced.matches,
      )
      if (
        updateOutlines ||
        previousLift !== node.body.position.y ||
        !this.outlines.has(id)
      ) {
        this.outlines.set(id, node.outline(this.project))
        this.projectRoutes = true
      }
      this.projectLabels ||= moving
      drawScene ||=
        moving || (playing && !steady && node.model.state === 'running')
      animate ||=
        moving || (playing && !steady && node.model.state === 'running')
    }
    animate = this.advanceOrbits(elapsed, playing, radii) || animate
    animate = this.revealInspectorSelection(time) || animate
    if (this.projectRoutes) {
      this.projectLabels = true
      for (const id of this.outlines.keys()) {
        if (!this.placements.has(id)) this.outlines.delete(id)
      }
      for (const [id, placement] of this.placements)
        if (id.startsWith('preset:'))
          this.outlines.set(id, agentOutline(this.project(placement.position)))
    }
    const pulses = new Map<ParticipantId, NodeFeedback>()
    const setFeedback = (id: ParticipantId, feedback?: NodeFeedback) => {
      if (feedback && feedback.strength > (pulses.get(id)?.strength ?? 0))
        pulses.set(id, feedback)
    }
    for (const visual of this.routes.values()) {
      const { id, sourceId, targetId } = visual.model.route
      if (this.projectRoutes || visual.detourMoving) {
        const source = this.placements.get(sourceId)
        const target = this.placements.get(targetId)
        const sourceOutline = this.outlines.get(sourceId)
        const targetOutline = this.outlines.get(targetId)
        if (source && target && sourceOutline && targetOutline) {
          visual.updateEndpoints(source, target)
          let avoidance = 0
          for (const [id, member] of [
            [sourceId, source],
            [targetId, target],
          ] as const) {
            if (!id.startsWith('preset:')) continue
            const participant = this.input?.nodes.find(
              ({ participant }) => participant.id === id,
            )?.participant
            const parent =
              participant?.parentId && this.placements.get(participant.parentId)
            if (parent)
              avoidance = Math.max(
                avoidance,
                routeDetourWeight(
                  this.project(parent.position).y,
                  this.project(member.position).y,
                ),
              )
          }
          const obstacles =
            avoidance > 0
              ? [...this.outlines].flatMap(([id, outline]) =>
                  id !== sourceId && id !== targetId ? [outline] : [],
                )
              : []
          visual.project(
            this.camera,
            this.width,
            this.height,
            sourceOutline,
            targetOutline,
            obstacles,
            this.lanes.get(id) ?? 0,
            avoidance,
            delta,
          )
          this.projectLabels = true
          animate ||= visual.detourMoving
        }
      }
      const feedback = visual.render(
        now,
        streamTime,
        steady,
        this.palette,
        elapsed,
        this.reduced.matches,
      )
      const recipient =
        feedback.echo &&
        this.input?.nodes.find(({ participant }) => participant.id === targetId)
          ?.participant
      const owner = recipient?.parentId && this.nodes.get(recipient.parentId)
      visual.syncEcho(
        feedback.echo,
        recipient && this.placements.get(targetId)?.position,
        owner?.body,
        this.camera,
      )
      setFeedback(sourceId, feedback.source)
      setFeedback(targetId, feedback.target)
      animate ||= playing && feedback.moving
      animate ||= feedback.fading
    }
    drawScene ||= this.projectRoutes || this.pulses.size > 0 || pulses.size > 0
    this.projectRoutes = false
    this.pulses.clear()
    for (const [id, feedback] of pulses) this.pulses.set(id, feedback)
    if (drawScene) this.renderer.render(this.scene, this.camera)
    if (this.projectLabels) {
      layoutLabels(
        this.stage,
        this.anchors(),
        this.routes,
        this.bottomInset,
        this.badgeSlots,
      )
      this.projectLabels = false
    }
    this.frame = 0
    if (animate) this.schedule()
    else this.lastFrameTime = 0
  }

  private pick(event: MouseEvent): TopologySelection {
    const bounds = this.stage.getBoundingClientRect()
    const x = event.clientX - bounds.left - this.stage.clientLeft
    const y = event.clientY - bounds.top - this.stage.clientTop
    for (const { id, center, radius } of this.anchors()) {
      if (
        center.visible &&
        Math.hypot(x - center.x, (y - center.y) / 0.76) < radius
      )
        return { kind: 'participant', id }
    }
    let best: TopologySelection = null
    let distance = 9
    for (const [id, route] of this.routes) {
      const candidate = route.hit(x, y, distance)
      if (candidate < distance) {
        distance = candidate
        best = { kind: 'route', id }
      }
    }
    return best
  }

  setHover(selection: TopologySelection = null) {
    const id = selection?.kind === 'participant' ? selection.id : undefined
    if (id !== this.hovered) {
      this.hovered = id
      this.invalidate()
    }
    this.hover(selection)
  }

  setFocus(id?: ParticipantId) {
    if (id === this.focused) return
    this.focused = id
    this.invalidate()
  }

  private configurePointer = (event: PointerEvent) => {
    if (event.button !== 0) return
    const modifier = event.ctrlKey || event.metaKey || event.shiftKey
    this.controls.mouseButtons.LEFT =
      event.altKey && !modifier ? MOUSE.ROTATE : MOUSE.PAN
  }

  private onPointerDown = (event: PointerEvent) => {
    this.down.set(event.clientX, event.clientY)
    this.dragged = false
  }

  private onPointerMove = (event: PointerEvent) => {
    if (
      event.buttons &&
      Math.hypot(event.clientX - this.down.x, event.clientY - this.down.y) >= 5
    )
      this.dragged = true
    const item = event.buttons ? null : this.pick(event)
    this.setHover(item)
    this.renderer.domElement.style.cursor = event.buttons
      ? 'grabbing'
      : item
        ? 'pointer'
        : 'grab'
  }

  private onPointerOut = () => this.setHover()

  private onClick = (event: MouseEvent) => {
    if (
      event.detail <= 1 &&
      !this.dragged &&
      Math.hypot(event.clientX - this.down.x, event.clientY - this.down.y) < 5
    )
      this.select(this.pick(event))
  }

  private handleContextLoss = () => this.contextLost()

  dispose() {
    cancelAnimationFrame(this.frame)
    this.stopVisibility()
    this.theme.disconnect()
    this.resize.disconnect()
    this.reduced.removeEventListener('change', this.onMotionPreference)
    this.controls.removeEventListener('change', this.cameraChanged)
    this.controls.removeEventListener('start', this.interactionStarted)
    this.controls.removeEventListener('end', this.interactionEnded)
    this.controls.dispose()
    const canvas = this.renderer.domElement
    canvas.removeEventListener('pointerdown', this.configurePointer, true)
    canvas.removeEventListener('pointerdown', this.onPointerDown)
    canvas.removeEventListener('pointermove', this.onPointerMove)
    canvas.removeEventListener('pointerout', this.onPointerOut)
    canvas.removeEventListener('click', this.onClick)
    canvas.removeEventListener('webglcontextlost', this.handleContextLoss)
    canvas.remove()
    for (const route of this.routes.values()) route.dispose()
    for (const node of this.nodes.values()) node.dispose()
    this.floor.geometry.dispose()
    this.floor.material.dispose()
    this.environment.dispose()
    this.renderer.dispose()
  }
}
