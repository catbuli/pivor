import {
  Box3,
  CubicBezierCurve3,
  PerspectiveCamera,
  Raycaster,
  Vector2,
  Vector3,
  MathUtils,
  type Camera,
} from 'three'
import type {
  Participant,
  ParticipantId,
  RunRelation,
  TopologyRoute,
} from './types'

export const cameraDistance = 18
export const cameraFov = 32
export const cameraElevation = MathUtils.degToRad(33)
export const viewDirection = new Vector3(
  0,
  Math.sin(cameraElevation),
  Math.cos(cameraElevation),
)
const viewUp = new Vector3(0, viewDirection.z, -viewDirection.y)
const viewSlope = Math.tan(MathUtils.degToRad(cameraFov / 2))
const fullTurn = Math.PI * 2
const orbitBrakeMs = 240
const orbitWaitMs = 600
const orbitRampMs = 480
export const presetOrbitPeriod = 36000
export const presetOrbitStart = MathUtils.degToRad(210)

const callerSlots = [
  [0.15, 0.32, 0.18],
  [0.2, 0.72, 0.04],
  [0.28, 0.08, 0.26],
  [0.1, 0.54, 0.1],
] as const
const providerSlots = {
  codex: [0.53, 0.35, 0.32],
  claude: [0.82, 0.21, 0.46],
  antigravity: [0.68, 0.76, 0.12],
  deepseek: [0.875, 0.52, 0.28],
  zcode: [0.445, 0.88, 0.04],
  hermes: [0.565, 0.06, 0.42],
} as const
const summarySlots = {
  codex: [0.38, 0.44, 0.22],
  claude: [0.71, 0.38, 0.3],
  antigravity: [0.78, 0.91, 0.14],
  deepseek: [0.93, 0.72, 0.22],
  zcode: [0.57, 0.69, 0.16],
  hermes: [0.72, 0.1, 0.27],
} as const

export type NodePlacement = { position: Vector3; radius: number }
export type PresetOrbit = {
  members: ParticipantId[]
}
export type OrbitMotion = {
  angle: number
  speed: number
  paused?: boolean
  elapsed?: number
  initialSpeed?: number
}

export function orbitAxes(
  parentRadiusPx: number,
  parentNameWidth: number,
  count: number,
) {
  const r = Math.max(18, parentRadiusPx)
  const spacingRadius = 26 / Math.sin(Math.PI / Math.max(2, count))
  const b0 = Math.ceil(Math.max(56, 0.78 * r + 46, spacingRadius))
  const a0 = Math.ceil(Math.max(72, 1.2 * b0))
  const scale = Math.max(
    1,
    Math.hypot((r + 22) / a0, (0.68 * r + 22) / b0),
    Math.hypot((parentNameWidth / 2 + 22) / a0, (0.78 * r + 45) / b0),
  )
  return { a: Math.ceil(a0 * scale), b: Math.ceil(b0 * scale) }
}

export function orbitPoint(
  center: ScreenCoordinate,
  axes: ReturnType<typeof orbitAxes>,
  angle: number,
  planeY: number,
  camera: Camera,
  width: number,
  height: number,
  ray: Raycaster,
  point: Vector3,
) {
  const x = center.x + Math.cos(angle) * axes.a
  const y = center.y + Math.sin(angle) * axes.b
  ray.setFromCamera(
    new Vector2((2 * x) / width - 1, 1 - (2 * y) / height),
    camera,
  )
  return ray.ray.at((planeY - ray.ray.origin.y) / ray.ray.direction.y, point)
}

export function advanceOrbit(
  motion: OrbitMotion,
  elapsed: number,
  paused: boolean,
): boolean {
  if (!paused && motion.paused && motion.speed > 0) {
    const remaining = orbitBrakeMs - (motion.elapsed ?? 0)
    if (elapsed <= remaining) paused = true
    else {
      advanceOrbit(motion, remaining, true)
      elapsed -= remaining
    }
  }
  if (motion.paused !== paused) {
    motion.paused = paused
    motion.initialSpeed = motion.speed
    motion.elapsed = 0
  }
  const from = motion.elapsed ?? 0
  const to = from + elapsed
  const initial = motion.initialSpeed ?? motion.speed
  const target = paused ? 0 : 1
  const delay = paused || initial === 1 ? 0 : orbitWaitMs
  const duration = paused ? orbitBrakeMs : orbitRampMs
  const phase = (time: number) =>
    MathUtils.clamp((time - delay) / duration, 0, 1)
  const integral = (time: number) => {
    const t = phase(time)
    return (
      initial * time +
      (target - initial) *
        (duration * (t ** 3 - 0.5 * t ** 4) +
          Math.max(0, time - delay - duration))
    )
  }
  const t = phase(to)
  motion.speed = MathUtils.lerp(initial, target, t * t * (3 - 2 * t))
  motion.elapsed = Math.min(to, delay + duration)
  const distance = integral(to) - integral(from)
  motion.angle =
    (motion.angle + (fullTurn * distance) / presetOrbitPeriod) % fullTurn
  return distance > 0 || (!paused && motion.speed < 1)
}

export function placeParticipants(participants: Participant[]) {
  const width = 1000
  const height = 660
  const camera = new PerspectiveCamera(cameraFov, width / height)
  camera.position.copy(viewDirection).multiplyScalar(cameraDistance)
  camera.lookAt(0, 0, 0)
  camera.updateMatrixWorld()
  const callers = participants.filter(({ kind }) => kind === 'caller')
  const ray = new Raycaster()
  const slots = new Map<ParticipantId, NodePlacement>()
  for (const participant of participants) {
    const { id, kind, cliId } = participant
    const slot =
      kind === 'caller'
        ? callers.length > 4
          ? [0.13, callers.indexOf(participant) / (callers.length - 1), 0.16]
          : callerSlots[callers.indexOf(participant)]
        : kind === 'provider' && cliId
          ? providerSlots[cliId]
          : kind === 'system' && cliId
            ? summarySlots[cliId]
          : undefined
    if (!slot) continue
    const [u, v, y] = slot
    const x = width * u
    const screenY = 100 + (height - 152) * v
    ray.setFromCamera(
      new Vector2((2 * x) / width - 1, 1 - (2 * screenY) / height),
      camera,
    )
    const position = ray.ray.at(
      (y - ray.ray.origin.y) / ray.ray.direction.y,
      new Vector3(),
    )
    const diameter = 82 * (0.9 + 0.2 * v) * (kind === 'system' ? 0.68 : kind === 'caller' ? 0.84 : 1)
    const depth = -position.clone().applyMatrix4(camera.matrixWorldInverse).z
    slots.set(id, {
      position,
      radius: (diameter * depth * viewSlope) / height,
    })
  }
  const groups = new Map<ParticipantId, ParticipantId[]>()
  for (const { id, parentId } of participants) {
    if (!parentId || !slots.has(parentId)) continue
    const group = groups.get(parentId) ?? []
    group.push(id)
    groups.set(parentId, group)
  }
  const orbits = new Map<ParticipantId, PresetOrbit>()
  for (const [parentId, members] of groups) {
    const parent = slots.get(parentId)
    if (!parent) continue
    orbits.set(parentId, { members: members.sort() })
    for (const id of members)
      slots.set(id, {
        position: parent.position.clone(),
        radius: parent.radius * 0.2,
      })
  }
  return { placements: slots, orbits }
}

export function fitParticipants(
  placements: Iterable<NodePlacement>,
  width: number,
  height: number,
  bottomInset = 0,
  margins: ReadonlyMap<NodePlacement, { x: number; y: number }> = new Map(),
) {
  const nodes = [...placements]
  const bounds = new Box3().setFromPoints(nodes.map(({ position }) => position))
  const center = bounds.getCenter(new Vector3())
  if (!nodes.length) return { center, distance: cameraDistance }

  const visibleHeight = Math.max(1, height - bottomInset)
  const horizontalPadding = Math.min(76, width * 0.22)
  const verticalPadding = Math.min(58, visibleHeight * 0.24)
  const corner = new Vector3()
  let distance = 3
  for (const node of nodes) {
    const { position, radius } = node
    const margin = margins.get(node)
    const horizontalSpace = Math.max(
      width * 0.14,
      width / 2 - (margin?.x ?? horizontalPadding),
    )
    const verticalSpace = Math.max(
      visibleHeight * 0.2,
      visibleHeight / 2 - (margin?.y ?? verticalPadding),
    )
    const horizontalSlope = (2 * viewSlope * horizontalSpace) / height
    const verticalSlope = (2 * viewSlope * verticalSpace) / height
    const footprint = radius * 1.24
    const depth = corner.copy(position).sub(center).dot(viewDirection)
    distance = Math.max(distance, depth + (radius * height) / (112 * viewSlope))
    for (const x of [-footprint, footprint]) {
      for (const z of [-footprint, footprint]) {
        for (const y of [-radius * 0.24, radius * 0.68]) {
          corner.set(x, y, z).add(position).sub(center)
          distance = Math.max(
            distance,
            corner.dot(viewDirection) +
              Math.max(
                Math.abs(corner.x) / horizontalSlope,
                Math.abs(corner.dot(viewUp)) / verticalSlope,
              ),
          )
        }
      }
    }
  }
  return { center, distance }
}

export function inspectorPanTarget(
  camera: PerspectiveCamera,
  viewport: { width: number; height: number },
  inspector: { left: number; top: number; bottom: number },
  anchors: readonly {
    position: Vector3
    depthPosition?: Vector3
    halfWidth: number
    halfHeight: number
  }[],
  target: Vector3,
  center: Vector3,
  radius: number,
) {
  const { width, height } = viewport
  const safeRight = inspector.left - 24
  if (safeRight <= 0) return
  let distance = 0
  const projected = new Vector3()
  for (const { position, depthPosition, halfWidth, halfHeight } of anchors) {
    if (halfWidth * 2 > safeRight) continue
    projected.copy(position).project(camera)
    const x = ((projected.x + 1) * width) / 2
    const y = ((1 - projected.y) * height) / 2
    if (y + halfHeight <= inspector.top || y - halfHeight >= inspector.bottom)
      continue
    const depth = -projected
      .copy(depthPosition ?? position)
      .applyMatrix4(camera.matrixWorldInverse).z
    if (depth <= 0) continue
    const overlap = x + halfWidth - safeRight
    distance = Math.max(
      distance,
      (2 * overlap * depth) / (width * camera.projectionMatrix.elements[0]),
    )
  }
  if (distance <= 0) return
  const right = new Vector3().setFromMatrixColumn(camera.matrixWorld, 0)
  const offset = target.clone().sub(center)
  const along = offset.dot(right)
  const remaining =
    Math.sqrt(Math.max(0, radius ** 2 - (offset.lengthSq() - along ** 2))) -
    along
  const step = Math.min(remaining, distance)
  if (step > 1e-6) return target.clone().addScaledVector(right, step)
}

export function routeCurve(
  route: TopologyRoute,
  source: NodePlacement,
  target: NodePlacement,
  curve = new CubicBezierCurve3(),
) {
  const from = source.position
  const to = target.position
  const { v0, v1, v2, v3 } = curve
  v0.copy(from).addScaledVector(new Vector3(0, 1, 0), source.radius * 0.18)
  v3.copy(to).addScaledVector(new Vector3(0, 1, 0), target.radius * 0.18)
  const { x, z } = v2.copy(to).sub(from).setY(0).normalize()
  const length = from.distanceTo(to)
  if (route.summaryFlow === 'original' && route.sourceId === route.targetId) {
    const radius = source.radius
    v0.add(new Vector3(-radius * 0.6, 0, 0))
    v3.add(new Vector3(radius * 0.6, 0, 0))
    v1.copy(v0).add(new Vector3(-radius * 2.6, radius * 3.5, -radius))
    v2.copy(v3).add(new Vector3(radius * 2.6, radius * 3.5, -radius))
    return curve
  }
  const handoff = route.relation === 'handoff' || route.relation === 'context_summary'
  const lift = Math.min(handoff ? 2.15 : 0.9, length * (handoff ? 0.43 : 0.2))
  const bend = handoff ? 0.48 : 0.22
  v1.set(x * length * 0.28 - z * bend, lift, z * length * 0.28 + x * bend).add(
    v0,
  )
  v2.set(
    -x * length * 0.27 - z * bend,
    lift,
    -z * length * 0.27 + x * bend,
  ).add(v3)
  return curve
}

export type ScreenCoordinate = { x: number; y: number }
export type ScreenOutline = (point: ScreenCoordinate) => number

export function agentOutline(center: ScreenCoordinate): ScreenOutline {
  return (point) => {
    const x = Math.abs(point.x - center.x) - 6.5
    const y = Math.abs(point.y - center.y) - 6.5
    return (
      Math.hypot(Math.max(0, x), Math.max(0, y)) +
      Math.min(0, Math.max(x, y)) -
      3
    )
  }
}

function cross(a: ScreenCoordinate, b: ScreenCoordinate, c: ScreenCoordinate) {
  return (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

export function projectedOutline(points: ScreenCoordinate[]): ScreenOutline {
  const sorted = points.sort((a, b) => a.x - b.x || a.y - b.y)
  const chain = (ordered: ScreenCoordinate[]) => {
    const result: ScreenCoordinate[] = []
    for (const point of ordered) {
      while (
        result.length >= 2 &&
        cross(result.at(-2)!, result.at(-1)!, point) <= 0
      )
        result.pop()
      result.push(point)
    }
    return result.slice(0, -1)
  }
  const vertices = [...chain(sorted), ...chain(sorted.reverse())]
  const segments = vertices.flatMap((from, index) => {
    const to = vertices[(index + 1) % vertices.length]
    const length = Math.hypot(to.x - from.x, to.y - from.y)
    return length ? [{ from, to, length }] : []
  })
  return (point) => {
    let distance = -Infinity
    for (const { from, to, length } of segments)
      distance = Math.max(distance, -cross(from, to, point) / length)
    return distance
  }
}

export function laneOffset(
  relation: RunRelation,
  relations: ReadonlySet<RunRelation>,
) {
  const order: RunRelation[] = ['dispatch', 'resume', 'handoff', 'context_summary']
  const lanes = order.filter((item) => relations.has(item))
  return (lanes.indexOf(relation) - (lanes.length - 1) / 2) * 16
}

export function pathOffset(t: number, pixels: number) {
  return 4 * t * (1 - t) * pixels
}

export function routeDetourWeight(parentY: number, agentY: number) {
  return MathUtils.smoothstep(parentY - agentY, -16, 16)
}

export function clipPath(
  count: number,
  sample: (t: number) => ScreenCoordinate,
  start: ScreenOutline,
  end: ScreenOutline,
) {
  const edge = (outline: ScreenOutline, direction: number, origin: number) => {
    if (outline(sample(origin)) >= 0) return origin
    for (let index = 1; index <= count; index++) {
      let outer = origin + (direction * index) / count
      if (outline(sample(outer)) < 0) continue
      let inner = origin + (direction * (index - 1)) / count
      for (let iteration = 0; iteration < 16; iteration++) {
        const mid = (inner + outer) / 2
        if (outline(sample(mid)) < 0) inner = mid
        else outer = mid
      }
      return outer
    }
    return origin + direction
  }
  return { from: edge(start, 1, 0), to: edge(end, -1, 1) }
}
