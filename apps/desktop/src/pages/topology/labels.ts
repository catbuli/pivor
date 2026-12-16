import type { RouteVisual, ScreenPoint } from './route-visual'
import type { RunRelation } from './types'

type Point = { x: number; y: number }
type Rect = Point & { width: number; height: number }

export type NodeAnchor = {
  id: string
  center: ScreenPoint
  rest: ScreenPoint
  radius: number
}

function clamp(value: number, min: number, max: number) {
  return Math.max(min, Math.min(max, value))
}

const badgeAnchors = {
  dispatch: { fraction: 0.3, offset: 22 },
  resume: { fraction: 0.53, offset: -20 },
  handoff: { fraction: 0.68, offset: 16 },
  context_summary: { fraction: 0.53, offset: 18 },
} satisfies Record<RunRelation, { fraction: number; offset: number }>

function clampRect(box: Rect, width: number, height: number): Rect {
  return {
    ...box,
    x: clamp(box.x, 12, Math.max(12, width - 12 - box.width)),
    y: clamp(box.y, 12, Math.max(12, height - 12 - box.height)),
  }
}

function place(element: HTMLElement | undefined, point?: Point) {
  if (!element) return
  const visibility = point ? 'visible' : 'hidden'
  if (element.style.visibility !== visibility)
    element.style.visibility = visibility
  if (point)
    element.style.transform = `translate3d(${point.x.toFixed(2)}px, ${point.y.toFixed(2)}px, 0)`
}

function positionBadges(
  groups: Map<string, Map<string, number>>,
  slots: Map<string, number>,
) {
  const current = new Set(
    [...groups.values()].flatMap((group) => [...group.keys()]),
  )
  for (const id of slots.keys()) if (!current.has(id)) slots.delete(id)

  const positions = new Map<string, number>()
  for (const group of groups.values()) {
    const occupied = [...group].flatMap(([id, height]) => {
      const offset = slots.get(id)
      return offset === undefined ? [] : [{ offset, height }]
    })
    for (const [id, height] of [...group].sort(([a], [b]) => a.localeCompare(b))) {
      if (slots.has(id)) continue
      const candidates = [
        0,
        ...occupied.flatMap((slot) => {
          const spacing = (slot.height + height) / 2
          return [slot.offset - spacing, slot.offset + spacing]
        }),
      ].sort((a, b) => Math.abs(a) - Math.abs(b) || b - a)
      const offset = candidates.find((candidate) =>
        occupied.every(
          (slot) => Math.abs(candidate - slot.offset) >= (slot.height + height) / 2,
        ),
      )!
      slots.set(id, offset)
      occupied.push({ offset, height })
    }
    for (const id of group.keys()) positions.set(id, slots.get(id)!)
  }
  return positions
}

export function layoutLabels(
  stage: HTMLElement,
  nodes: NodeAnchor[],
  routes: ReadonlyMap<string, RouteVisual>,
  bottomInset: number,
  badgeSlots: Map<string, number>,
) {
  const width = stage.clientWidth
  const height = stage.clientHeight - bottomInset
  const labels = new Map(
    [...stage.querySelectorAll<HTMLElement>('[data-topology-anchor]')].map(
      (element) => [
        element.dataset.topologyAnchor,
        {
          element,
          width: element.offsetWidth,
          height: element.offsetHeight,
        },
      ],
    ),
  )
  for (const { id, center } of nodes) {
    const icon = labels.get(`icon:${id}`)
    if (!center.visible || !icon) {
      place(icon?.element)
      continue
    }
    const hitbox = {
      x: center.x - icon.width / 2,
      y: center.y - (id.startsWith('preset:') ? 16 : icon.height / 2),
    }
    place(icon.element, hitbox)
  }

  const names = nodes.filter(({ id }) => !id.startsWith('preset:'))
  for (const { id, radius, rest } of names) {
    const label = labels.get(id)
    if (!label) continue
    if (!rest.visible) {
      place(label.element)
      continue
    }
    const { width: w, height: h } = label
    const box = clampRect(
      { x: rest.x - w / 2, y: rest.y + radius * 0.78 + 8, width: w, height: h },
      width,
      height,
    )
    place(label.element, box)
  }

  const siblingBadges = new Map<string, Map<string, number>>()
  for (const [id, visual] of routes) {
    const badge = labels.get(id)
    if (!badge || badge.element.classList.contains('topology-route-keyboard'))
      continue
    const { sourceId, relation } = visual.model.route
    const key = JSON.stringify([sourceId, relation])
    const group = siblingBadges.get(key) ?? new Map<string, number>()
    group.set(id, Math.max(22, badge.height + 2))
    siblingBadges.set(key, group)
  }
  const badgePositions = positionBadges(siblingBadges, badgeSlots)

  for (const [id, visual] of routes) {
    const badge = labels.get(id)
    if (!badge) continue
    const { fraction, offset } = badgeAnchors[visual.model.route.relation]
    const { point } = visual.anchor(fraction, offset)
    if (!point.visible) {
      place(badge.element)
      continue
    }
    const slotOffset = badgePositions.get(id) ?? 0
    place(badge.element, {
      x: clamp(point.x - badge.width / 2, 12, Math.max(12, width - 12 - badge.width)),
      y: clamp(
        point.y + slotOffset - badge.height / 2,
        12,
        Math.max(12, height - 12 - badge.height),
      ),
    })
  }
}
