import {
  Box3,
  CubicBezierCurve3,
  PerspectiveCamera,
  Raycaster,
  Vector2,
  Vector3,
  MathUtils,
} from 'three'
import type { Participant, ParticipantId, TopologyRoute } from './types'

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

export type NodePlacement = { position: Vector3; radius: number }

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
        ? callerSlots[callers.indexOf(participant)]
        : kind === 'provider' && cliId
          ? providerSlots[cliId]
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
    const diameter = 82 * (0.9 + 0.2 * v) * (kind === 'caller' ? 0.84 : 1)
    const depth = -position.clone().applyMatrix4(camera.matrixWorldInverse).z
    slots.set(id, {
      position,
      radius: (diameter * depth * viewSlope) / height,
    })
  }
  const presets = participants
    .filter(({ parentId }) => !!parentId)
    .sort((a, b) => a.id.localeCompare(b.id))
  for (const { id, parentId } of presets) {
    const parent = parentId && slots.get(parentId)
    if (parent) slots.set(id, placePreset(parent, slots))
  }
  return slots
}

function placePreset(
  parent: NodePlacement,
  occupied: ReadonlyMap<ParticipantId, NodePlacement>,
): NodePlacement {
  const radius = parent.radius * 0.7
  const direction = Math.atan2(parent.position.z, parent.position.x - 1.5)
  const spacing = radius * 2.65
  const position = new Vector3()
  for (let orbit = (parent.radius + radius) * 1.5; ; orbit += spacing) {
    const step = 2 * Math.asin(spacing / (2 * orbit))
    const count = Math.floor(1.45 / step)
    for (let index = 0; index <= count * 2; index++) {
      const offset = Math.ceil(index / 2) * (index % 2 ? 1 : -1)
      const angle = direction + offset * step
      position
        .copy(parent.position)
        .add(new Vector3(Math.cos(angle) * orbit, 0, Math.sin(angle) * orbit))
      const clear = [...occupied.values()].every(
        (node) =>
          Math.hypot(
            position.x - node.position.x,
            (position.z - node.position.z) * 0.8,
          ) >=
          (radius + node.radius) * 1.15,
      )
      if (clear) return { position, radius }
    }
  }
}

export function fitParticipants(
  placements: Iterable<NodePlacement>,
  width: number,
  height: number,
  bottomInset = 0,
) {
  const nodes = [...placements]
  const bounds = new Box3().setFromPoints(nodes.map(({ position }) => position))
  const center = bounds.getCenter(new Vector3())
  if (!nodes.length) return { center, distance: cameraDistance }

  const visibleHeight = Math.max(1, height - bottomInset)
  const horizontalPadding = Math.min(76, width * 0.22)
  const verticalPadding = Math.min(58, visibleHeight * 0.24)
  const horizontalSlope = (viewSlope * (width - horizontalPadding * 2)) / height
  const verticalSlope =
    (viewSlope * (visibleHeight - verticalPadding * 2)) / height
  const corner = new Vector3()
  let distance = 3
  for (const { position, radius } of nodes) {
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

export function routeCurve(
  route: TopologyRoute,
  source: NodePlacement,
  target: NodePlacement,
) {
  const from = source.position
  const to = target.position
  const a = source.radius
  const b = target.radius
  if (route.sourceId === route.targetId) {
    return new CubicBezierCurve3(
      from.clone().add(new Vector3(a * 0.87, a * 0.18, -a * 0.42)),
      from.clone().add(new Vector3(a * 3.1, a * 0.9, -a * 1.7)),
      from.clone().add(new Vector3(a * 3, a * 0.65, a * 2.1)),
      from.clone().add(new Vector3(a * 0.91, a * 0.18, a * 0.37)),
    )
  }
  const direction = to.clone().sub(from).setY(0).normalize()
  const launch = route.sourceId.startsWith('caller:')
    ? new Vector3(1, 0, 0)
    : direction
  const start = from
    .clone()
    .addScaledVector(launch, a)
    .add(new Vector3(0, a * 0.18, 0))
  const end = to
    .clone()
    .addScaledVector(direction, -b)
    .add(new Vector3(0, b * 0.18, 0))
  const length = from.distanceTo(to)
  const handoff = route.relation === 'handoff'
  const lift = new Vector3(
    0,
    Math.min(handoff ? 2.15 : 0.9, length * (handoff ? 0.43 : 0.2)),
    0,
  )
  const bend = new Vector3(-direction.z, 0, direction.x).multiplyScalar(
    handoff ? 0.48 : 0.22,
  )
  return new CubicBezierCurve3(
    start,
    start
      .clone()
      .addScaledVector(launch, length * 0.28)
      .add(bend)
      .add(lift),
    end
      .clone()
      .addScaledVector(direction, -length * 0.27)
      .add(bend)
      .add(lift),
    end,
  )
}
