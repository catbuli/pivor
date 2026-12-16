import {
  BufferGeometry,
  Color,
  DirectionalLight,
  DoubleSide,
  HemisphereLight,
  LineDashedMaterial,
  LineSegments,
  MathUtils,
  Mesh,
  MeshBasicMaterial,
  PerspectiveCamera,
  PlaneGeometry,
  PMREMGenerator,
  Scene,
  ShaderMaterial,
  Vector2,
  Vector3,
  WebGLRenderer,
} from 'three'
import { OrbitControls } from 'three/addons/controls/OrbitControls.js'
import { isPageVisible, observePageVisibility } from '@/lib/page-visibility'
import { layoutLabels } from './labels'
import {
  cameraDistance,
  cameraFov,
  fitParticipants,
  placeParticipants,
  routeCurve,
  viewDirection,
  type NodePlacement,
} from './layout'
import { NodeVisual, type NodeFeedback } from './node-visual'
import { palettes, type TopologyPalette } from './palette'
import { demoDuration, demoEpoch, demoTimeAt, type DemoClock } from './motion'
import { RouteVisual } from './route-visual'
import type {
  EdgeVisualModel,
  NodeVisualModel,
  ParticipantId,
  TopologySelection,
} from './types'

type SceneInput = {
  nodes: NodeVisualModel[]
  edges: EdgeVisualModel[]
  focusRouteId?: string
  demoClock?: DemoClock
  scrubbing: boolean
}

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
  private readonly affiliations = new LineSegments(
    new BufferGeometry(),
    new LineDashedMaterial({
      dashSize: 0.075,
      gapSize: 0.055,
      transparent: true,
      opacity: 0.28,
      depthWrite: false,
    }),
  )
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
  private layoutKey = ''
  private width = 0
  private height = 0
  private bottomInset = 0
  private interacting = false
  private cameraAdjusted = false
  private frame = 0
  private projectRoutes = true
  private projectLabels = true
  private lastFrameTime = 0
  private dragged = false
  private hovered?: ParticipantId

  constructor(
    private readonly stage: HTMLElement,
    private readonly select: (selection: TopologySelection) => void,
    private readonly contextLost: () => void,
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
    this.scene.add(this.floor, this.affiliations)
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
    this.controls.enablePan = false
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
    canvas.addEventListener('pointerdown', this.onPointerDown)
    canvas.addEventListener('pointermove', this.onPointerMove)
    canvas.addEventListener('pointerleave', this.onPointerLeave)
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
    this.input = input
    if (changedMode) this.updateViewport()
    const changedLayout = this.syncGeometry()
    if (!this.cameraAdjusted && (changedMode || changedLayout)) this.reset()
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
      this.placements = placeParticipants(
        nodes.map(({ participant }) => participant),
      )
      this.syncAffiliations(nodes)
      for (const visual of this.routes.values()) visual.dispose()
      this.routes.clear()
    }

    for (const [id, visual] of this.nodes) {
      if (this.placements.has(id)) continue
      visual.dispose()
      this.nodes.delete(id)
    }
    for (const model of nodes) {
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
    for (const [id, visual] of this.routes) {
      if (ids.has(id)) continue
      visual.dispose()
      this.routes.delete(id)
    }
    for (const model of edges) {
      const { id, sourceId, targetId } = model.route
      const existing = this.routes.get(id)
      if (existing) {
        existing.model = model
        continue
      }
      const source = this.placements.get(sourceId)
      const target = this.placements.get(targetId)
      if (!source || !target) continue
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

  private syncAffiliations(nodes: NodeVisualModel[]) {
    const points: Vector3[] = []
    for (const { participant } of nodes) {
      if (!participant.parentId) continue
      const source = this.placements.get(participant.parentId)
      const target = this.placements.get(participant.id)
      if (!source || !target) continue
      const direction = target.position.clone().sub(source.position).normalize()
      points.push(
        source.position
          .clone()
          .addScaledVector(direction, source.radius * 0.96),
        target.position
          .clone()
          .addScaledVector(direction, -target.radius * 0.96),
      )
    }
    this.affiliations.geometry.dispose()
    this.affiliations.geometry = new BufferGeometry().setFromPoints(points)
    if (points.length) this.affiliations.computeLineDistances()
    this.affiliations.visible = points.length > 0
  }

  reset = () => {
    if (!this.width || !this.height) return
    this.cameraAdjusted = false
    const { center, distance } = fitParticipants(
      this.placements.values(),
      this.width,
      this.height,
      this.bottomInset,
    )
    const damping = this.controls.enableDamping
    this.controls.enableDamping = false
    this.controls.update()
    this.controls.minDistance = distance / 1.7
    this.controls.maxDistance = distance * 1.8
    this.controls.target.copy(center)
    this.camera.position.copy(center).addScaledVector(viewDirection, distance)
    this.camera.far = Math.max(160, distance * 4)
    this.camera.updateProjectionMatrix()
    this.controls.update()
    this.controls.enableDamping = damping
    this.cameraChanged()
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
      if (!this.cameraAdjusted) this.reset()
    }
  }

  private applyTheme = () => {
    const dark = document.documentElement.dataset.theme === 'dark'
    this.palette = palettes[dark ? 'dark' : 'light']
    this.scene.environmentIntensity = this.palette.environment
    this.floor.material.uniforms.dotColor.value.set(this.palette.floorDot)
    this.floor.material.uniforms.dotOpacity.value = this.palette.floorOpacity
    this.affiliations.material.color.set(this.palette.succeeded)
    this.invalidate()
  }

  private onMotionPreference = () => {
    this.controls.enableDamping = !this.reduced.matches
    this.invalidate()
  }

  private interactionStarted = () => {
    this.interacting = true
  }

  private interactionEnded = () => {
    this.interacting = false
  }

  private cameraChanged = () => {
    if (this.interacting) this.cameraAdjusted = true
    this.projectRoutes = true
    this.invalidate()
  }

  private invalidate = () => {
    this.projectLabels = true
    this.schedule()
  }

  private schedule() {
    if (!this.frame && this.width && isPageVisible())
      this.frame = requestAnimationFrame(this.render)
  }

  private project(point: Vector3) {
    const p = this.projection.copy(point).project(this.camera)
    return {
      x: ((p.x + 1) * this.width) / 2,
      y: ((1 - p.y) * this.height) / 2,
      visible: Math.abs(p.x) <= 1 && Math.abs(p.y) <= 1 && Math.abs(p.z) <= 1,
    }
  }

  private anchors() {
    return [...this.nodes].map(([id, node]) => {
      const centerWorld = node.body.localToWorld(new Vector3(0, node.top, 0))
      const center = this.project(centerWorld)
      centerWorld.y -= node.body.position.y * node.group.scale.y
      const rest = this.project(centerWorld)
      const edgeWorld = node.body.localToWorld(new Vector3(1, node.top, 0))
      edgeWorld.y -= node.body.position.y * node.group.scale.y
      const edge = this.project(edgeWorld)
      return {
        id,
        center,
        rest,
        radius: Math.hypot(edge.x - rest.x, edge.y - rest.y),
      }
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
    const delta = this.lastFrameTime
      ? Math.min(40, time - this.lastFrameTime)
      : 16
    this.lastFrameTime = time
    let animate = this.controls.update()
    this.camera.updateMatrixWorld()
    if (this.projectRoutes) {
      for (const route of this.routes.values())
        route.project((point) => this.project(point), this.width, this.height)
      this.projectRoutes = false
    }
    const pulses = new Map<ParticipantId, NodeFeedback>()
    const setFeedback = (id: ParticipantId, feedback?: NodeFeedback) => {
      if (feedback && feedback.strength > (pulses.get(id)?.strength ?? 0))
        pulses.set(id, feedback)
    }
    for (const visual of this.routes.values()) {
      const feedback = visual.render(now, streamTime, steady, this.palette)
      setFeedback(visual.model.route.sourceId, feedback.source)
      setFeedback(visual.model.route.targetId, feedback.target)
      animate ||= playing && feedback.moving
      this.projectLabels ||=
        feedback.leaderMoved &&
        visual.model.route.id === this.input?.focusRouteId
    }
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
      const moving = node.render(
        streamTime,
        delta,
        radius,
        this.palette,
        id === this.hovered,
        steady,
        pulses.get(id),
      )
      this.projectLabels ||= moving
      animate ||=
        moving || (playing && !steady && node.model.state === 'running')
    }
    this.renderer.render(this.scene, this.camera)
    if (this.projectLabels) {
      this.projectLabels = layoutLabels(
        this.stage,
        this.anchors(),
        this.routes,
        this.input?.focusRouteId,
        steady ? 1 : 1 - Math.exp(-delta / 65),
        this.bottomInset,
      )
      animate ||= this.projectLabels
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

  setHover(id?: ParticipantId) {
    if (id === this.hovered) return
    this.hovered = id
    this.invalidate()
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
    this.setHover(item?.kind === 'participant' ? item.id : undefined)
    this.renderer.domElement.style.cursor = event.buttons
      ? 'grabbing'
      : item
        ? 'pointer'
        : 'grab'
  }

  private onPointerLeave = () => this.setHover()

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
    canvas.removeEventListener('pointerdown', this.onPointerDown)
    canvas.removeEventListener('pointermove', this.onPointerMove)
    canvas.removeEventListener('pointerleave', this.onPointerLeave)
    canvas.removeEventListener('click', this.onClick)
    canvas.removeEventListener('webglcontextlost', this.handleContextLoss)
    canvas.remove()
    for (const route of this.routes.values()) route.dispose()
    for (const node of this.nodes.values()) node.dispose()
    this.floor.geometry.dispose()
    this.floor.material.dispose()
    this.affiliations.geometry.dispose()
    this.affiliations.material.dispose()
    this.environment.dispose()
    this.renderer.dispose()
  }
}
