import type { RouteVisual, ScreenPoint } from './route-visual'

type Point = { x: number; y: number }
type Rect = Point & { width: number; height: number }

export type NodeAnchor = {
  id: string
  center: ScreenPoint
  rest: ScreenPoint
  radius: number
}

const focusAnchors = [0.48, 0.36, 0.6]
const focusMemory = new WeakMap<
  HTMLElement,
  { routeId?: string; fraction: number; candidateIndex: number; box: Rect }
>()

function clamp(value: number, min: number, max: number) {
  return Math.max(min, Math.min(max, value))
}

function overlapArea(box: Rect, occupied: Rect[]) {
  let area = 0
  for (const other of occupied) {
    const ox = Math.max(
      0,
      Math.min(box.x + box.width, other.x + other.width) -
        Math.max(box.x, other.x),
    )
    const oy = Math.max(
      0,
      Math.min(box.y + box.height, other.y + other.height) -
        Math.max(box.y, other.y),
    )
    area += ox * oy
  }
  return area
}

function clampRect(box: Rect, width: number, height: number): Rect {
  return {
    ...box,
    x: clamp(box.x, 12, Math.max(12, width - 12 - box.width)),
    y: clamp(box.y, 12, Math.max(12, height - 12 - box.height)),
  }
}

function nearest(rect: Rect, point: Point): Point {
  return {
    x: Math.max(rect.x, Math.min(rect.x + rect.width, point.x)),
    y: Math.max(rect.y, Math.min(rect.y + rect.height, point.y)),
  }
}

function leaderEnd(rect: Rect, point: Point) {
  const radius = 12
  const corner = nearest(
    {
      x: rect.x + radius,
      y: rect.y + radius,
      width: rect.width - radius * 2,
      height: rect.height - radius * 2,
    },
    point,
  )
  const dx = point.x - corner.x
  const dy = point.y - corner.y
  const distance = Math.hypot(dx, dy)
  if (distance <= radius + 1) return
  return {
    x: corner.x + (dx * radius) / distance,
    y: corner.y + (dy * radius) / distance,
  }
}

function focusCandidates(point: Point, width: number, height: number): Rect[] {
  return [
    { x: point.x - width / 2, y: point.y - 28 - height },
    { x: point.x - width / 2, y: point.y + 28 },
    { x: point.x + 30, y: point.y - 16 - height },
    { x: point.x - 30 - width, y: point.y - 16 - height },
    { x: point.x + 30, y: point.y + 16 },
    { x: point.x - 30 - width, y: point.y + 16 },
  ].map(({ x, y }) => ({ x, y, width, height }))
}

function place(element: HTMLElement | undefined, box?: Rect) {
  if (!element) return
  const visibility = box ? 'visible' : 'hidden'
  if (element.style.visibility !== visibility)
    element.style.visibility = visibility
  if (box)
    element.style.transform = `translate3d(${box.x.toFixed(2)}px, ${box.y.toFixed(2)}px, 0)`
}

function boxAt(element: HTMLElement, x: number, y: number): Rect {
  return { x, y, width: element.offsetWidth, height: element.offsetHeight }
}

export function layoutLabels(
  stage: HTMLElement,
  nodes: NodeAnchor[],
  routes: ReadonlyMap<string, RouteVisual>,
  focusRouteId: string | undefined,
  blend: number,
  bottomInset: number,
) {
  const width = stage.clientWidth
  const height = stage.clientHeight - bottomInset
  const labels = new Map(
    [...stage.querySelectorAll<HTMLElement>('[data-topology-anchor]')].map(
      (element) => [element.dataset.topologyAnchor, element],
    ),
  )
  const leader = stage.querySelector<SVGLineElement>('.topology-leader line')
  const occupied: Rect[] = []
  for (const { id, center, radius } of nodes) {
    const icon = labels.get(`icon:${id}`)
    if (!center.visible || !icon) {
      place(icon)
      continue
    }
    place(
      icon,
      boxAt(
        icon,
        center.x - icon.offsetWidth / 2,
        center.y - icon.offsetHeight / 2,
      ),
    )
    occupied.push({
      x: center.x - radius,
      y: center.y - radius * 0.6,
      width: radius * 2,
      height: radius * 1.3,
    })
  }

  const names = [...nodes].sort(
    (a, b) =>
      Number(a.id.startsWith('preset:')) - Number(b.id.startsWith('preset:')),
  )
  for (const { id, radius, rest } of names) {
    const label = labels.get(id)
    if (!label) continue
    if (!rest.visible) {
      place(label)
      continue
    }
    const { width: w, height: h } = boxAt(label, 0, 0)
    const below = { x: rest.x - w / 2, y: rest.y + radius * 0.78 + 8 }
    const positions = id.startsWith('preset:')
      ? [
          below,
          { x: below.x, y: rest.y - radius * 0.65 - h - 6 },
          { x: rest.x + radius + 6, y: rest.y - h / 2 },
          { x: rest.x - radius - w - 6, y: rest.y - h / 2 },
        ]
      : [below]
    let box: Rect | undefined
    let bestOverlap = Infinity
    for (const position of positions) {
      const candidate = clampRect(
        { ...position, width: w, height: h },
        width,
        height,
      )
      const overlap = overlapArea(candidate, occupied)
      if (overlap < bestOverlap) {
        bestOverlap = overlap
        box = candidate
      }
      if (!overlap) break
    }
    place(label, box)
    if (box) occupied.push(box)
  }

  for (const [id, visual] of routes) {
    const badge = labels.get(id)
    if (!badge) continue
    const { point } = visual.anchor(0.32, 15)
    const box = boxAt(
      badge,
      point.x - badge.offsetWidth / 2,
      point.y - badge.offsetHeight / 2,
    )
    place(badge, point.visible ? box : undefined)
    if (point.visible && !badge.classList.contains('topology-route-keyboard'))
      occupied.push(box)
  }

  const focus = labels.get('focus')
  const route = focusRouteId && routes.get(focusRouteId)
  let link: [Point, Point] | undefined
  let moving = false
  if (focus) {
    const box = clampRect(boxAt(focus, 16, 12), width, height)
    let target = box
    let fraction = focusAnchors[0]
    let candidateIndex = -1
    const previous = focusMemory.get(focus)
    if (route) {
      if (
        previous &&
        previous.routeId === focusRouteId &&
        previous.candidateIndex >= 0
      ) {
        const { point } = route.anchor(previous.fraction)
        if (point.visible) {
          const kept = clampRect(
            focusCandidates(point, box.width, box.height)[
              previous.candidateIndex
            ],
            width,
            height,
          )
          if (overlapArea(kept, occupied) === 0) {
            target = kept
            fraction = previous.fraction
            candidateIndex = previous.candidateIndex
          }
        }
      }
      if (candidateIndex < 0) {
        let best:
          | {
              rect: Rect
              fraction: number
              index: number
              overlap: number
            }
          | undefined
        for (const anchor of focusAnchors) {
          const { point } = route.anchor(anchor)
          if (!point.visible) continue
          const candidates = focusCandidates(point, box.width, box.height)
          for (let index = 0; index < candidates.length; index += 1) {
            const candidate = clampRect(candidates[index], width, height)
            const end = nearest(candidate, point)
            if (Math.hypot(end.x - point.x, end.y - point.y) > 108) continue
            const overlap = overlapArea(candidate, occupied)
            if (overlap === 0) {
              best = { rect: candidate, fraction: anchor, index, overlap: 0 }
              break
            }
            if (!best || overlap < best.overlap) {
              best = { rect: candidate, fraction: anchor, index, overlap }
            }
          }
          if (best?.overlap === 0) break
        }
        if (best) {
          target = best.rect
          fraction = best.fraction
          candidateIndex = best.index
        }
      }
    }
    let rendered = target
    if (
      previous &&
      blend < 1 &&
      Math.hypot(target.x - previous.box.x, target.y - previous.box.y) > 0.25
    ) {
      rendered = clampRect(
        {
          ...target,
          x: previous.box.x + (target.x - previous.box.x) * blend,
          y: previous.box.y + (target.y - previous.box.y) * blend,
        },
        width,
        height,
      )
      moving = Math.hypot(target.x - rendered.x, target.y - rendered.y) > 0.25
    }
    focusMemory.set(focus, {
      routeId: focusRouteId,
      fraction,
      candidateIndex,
      box: rendered,
    })
    place(focus, rendered)
    const point = route ? route.leaderAnchor(fraction) : undefined
    const end = point && leaderEnd(rendered, point)
    if (point && end) link = [point, end]
  }
  if (leader) {
    leader.style.visibility = link ? 'visible' : 'hidden'
    if (link) {
      const [start, end] = link
      leader.setAttribute('x1', String(start.x))
      leader.setAttribute('y1', String(start.y))
      leader.setAttribute('x2', String(end.x))
      leader.setAttribute('y2', String(end.y))
    }
  }

  return moving
}
