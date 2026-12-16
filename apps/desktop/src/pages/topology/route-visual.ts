import {
  BufferAttribute,
  BufferGeometry,
  Color,
  DynamicDrawUsage,
  Group,
  MathUtils,
  Mesh,
  Vector2,
  Vector3,
  type Camera,
  type CubicBezierCurve3,
} from 'three'
import {
  clipPath,
  pathOffset,
  routeCurve,
  type NodePlacement,
  type ScreenOutline,
} from './layout'
import {
  clamp01,
  easeOut,
  FocusOpacity,
  stableHash,
  terminalState,
  transitionDuration,
  transitionProgress,
} from './motion'
import type { NodeFeedback } from './node-visual'
import type { TopologyPalette } from './palette'
import { echoBeat, RouteEcho, type RouteEchoFrame } from './route-echo'
import { markerMaterial, ribbonMaterial } from './route-shader'
import type { EdgeVisualModel, RouteState } from './types'

const sampleCount = 80
const maxMarkers = 16
const launchArrival = 0.2 + 0.66
const detourOffsets = Array.from({ length: 6 }, (_, index) => [
  16 * (index + 1),
  -16 * (index + 1),
]).flat()
const glyph = {
  arrow: 0,
  hollow: 1,
  diamond: 2,
  pause: 3,
  failure: 4,
  spark: 5,
  doubleArrow: 6,
} as const
export type ScreenPoint = { x: number; y: number; visible: boolean }

class Markers {
  private readonly geometry = new BufferGeometry()
  private readonly material = markerMaterial()
  private readonly center = new BufferAttribute(
    new Float32Array(maxMarkers * 12),
    2,
  ).setUsage(DynamicDrawUsage)
  private readonly direction = this.center.clone()
  private readonly offset = this.center.clone()
  private readonly style = new BufferAttribute(
    new Float32Array(maxMarkers * 6),
    1,
  ).setUsage(DynamicDrawUsage)
  private readonly strength = this.style.clone()
  private readonly tint = new BufferAttribute(
    new Float32Array(maxMarkers * 18),
    3,
  ).setUsage(DynamicDrawUsage)
  private readonly color = new Color()
  readonly mesh = new Mesh(this.geometry, this.material)
  count = 0

  constructor() {
    this.geometry.setAttribute(
      'position',
      new BufferAttribute(new Float32Array(maxMarkers * 18), 3),
    )
    this.geometry.setAttribute('center', this.center)
    this.geometry.setAttribute('direction', this.direction)
    this.geometry.setAttribute('offset', this.offset)
    this.geometry.setAttribute('style', this.style)
    this.geometry.setAttribute('strength', this.strength)
    this.geometry.setAttribute('tint', this.tint)
    this.mesh.frustumCulled = false
    this.mesh.renderOrder = 8
  }

  add(
    point: ScreenPoint,
    tangent: Vector2,
    style: number,
    tint: string,
    alpha: number,
  ) {
    if (!point.visible || alpha <= 0 || this.count >= maxMarkers) return
    this.color.set(tint)
    const corners = [
      [-9, -9],
      [9, -9],
      [-9, 9],
      [-9, 9],
      [9, -9],
      [9, 9],
    ]
    corners.forEach(([x, y], index) => {
      const vertex = this.count * 6 + index
      this.center.setXY(vertex, point.x, point.y)
      this.direction.setXY(vertex, tangent.x, tangent.y)
      this.offset.setXY(vertex, x, y)
      this.style.setX(vertex, style)
      this.strength.setX(vertex, alpha)
      this.tint.setXYZ(vertex, this.color.r, this.color.g, this.color.b)
    })
    this.count++
  }

  sync(width: number, height: number) {
    this.geometry.setDrawRange(0, this.count * 6)
    this.material.uniforms.viewport.value.set(width, height)
    for (const name of [
      'center',
      'direction',
      'offset',
      'style',
      'strength',
      'tint',
    ])
      this.geometry.attributes[name].needsUpdate = true
  }

  dispose() {
    this.geometry.dispose()
    this.material.dispose()
  }
}

export class RouteVisual {
  private readonly focusOpacity = new FocusOpacity()
  readonly group = new Group()
  private readonly points = Array.from(
    { length: sampleCount + 1 },
    () => new Vector3(),
  )
  private readonly samples = this.points.map(() => new Vector3())
  private readonly distances = new Float32Array(sampleCount + 1)
  private readonly geometry = new BufferGeometry()
  private readonly material = ribbonMaterial()
  private readonly markers = new Markers()
  private readonly ribbon = new Mesh(this.geometry, this.material)
  private echo?: RouteEcho
  private phase: number
  private pinnedPhase = false
  private readonly cycle: number
  private readonly travelSpan: number
  private readonly screen: ScreenPoint[] = this.points.map(() => ({
    x: 0,
    y: 0,
    visible: false,
  }))
  private width = 1
  private height = 1
  private length = 1
  private alpha = 0
  private min = 0
  private max = 1
  private gap = 0
  private detour?: number
  private preferredDetour = 0
  private targetDetour = 0
  private projected = false

  get detourMoving() {
    return this.detour !== undefined && this.detour !== this.targetDetour
  }

  constructor(
    public model: EdgeVisualModel,
    private readonly curve: CubicBezierCurve3,
  ) {
    const hash = stableHash(model.route.id)
    const speed = 220 + (hash % 61)
    const interval = 180 + (hash % 241)
    this.phase = hash % 8191
    const worldTravel = Math.max(
      850,
      Math.min(2400, ((curve.getLength() * 48) / speed) * 1000),
    )
    this.travelSpan = worldTravel
    this.cycle = worldTravel + interval
    const sides: number[] = []
    const indices: number[] = []
    this.points.forEach((_, index) => {
      sides.push(-1, 1)
      const first = index * 2
      if (index)
        indices.push(first - 2, first - 1, first, first - 1, first + 1, first)
    })
    this.geometry.setIndex(indices)
    for (const name of ['position', 'before', 'after'])
      this.geometry.setAttribute(
        name,
        new BufferAttribute(
          new Float32Array(this.points.length * 6),
          3,
        ).setUsage(DynamicDrawUsage),
      )
    this.geometry.setAttribute(
      'side',
      new BufferAttribute(new Float32Array(sides), 1),
    )
    this.geometry.setAttribute(
      'arcDistance',
      new BufferAttribute(new Float32Array(this.points.length * 2), 1).setUsage(
        DynamicDrawUsage,
      ),
    )
    this.geometry.setAttribute(
      'progress',
      new BufferAttribute(
        Float32Array.from(
          sides,
          (_, index) => Math.floor(index / 2) / sampleCount,
        ),
        1,
      ),
    )
    this.ribbon.frustumCulled = false
    this.ribbon.renderOrder = 1
    this.group.add(this.ribbon, this.markers.mesh)
  }

  updateEndpoints(source: NodePlacement, target: NodePlacement) {
    routeCurve(this.model.route, source, target, this.curve)
  }

  syncEcho(
    frame: RouteEchoFrame | undefined,
    agent: Vector3 | undefined,
    body: Group | undefined,
    camera: Camera,
  ) {
    if (!frame || !agent || !body) {
      this.echo?.hide()
      return
    }
    this.echo ??= new RouteEcho(this.group)
    this.echo.render(frame, agent, body, camera, this.width, this.height)
  }

  project(
    camera: Camera,
    width: number,
    height: number,
    source: ScreenOutline,
    target: ScreenOutline,
    obstacles: ScreenOutline[],
    lane: number,
    avoidance: number,
    delta: number,
  ) {
    this.width = width
    this.height = height
    this.samples.forEach((point, index) => {
      this.curve.getPoint(index / sampleCount, point).project(camera)
      point.x = ((point.x + 1) * width) / 2
      point.y = ((1 - point.y) * height) / 2
    })
    const first = this.samples[0]
    const last = this.samples[sampleCount]
    const normal = new Vector2(first.y - last.y, last.x - first.x).normalize()
    const point = new Vector3()
    const sample = (t: number, offset: number) => {
      const index = Math.min(sampleCount - 1, Math.floor(t * sampleCount))
      point.lerpVectors(
        this.samples[index],
        this.samples[index + 1],
        t * sampleCount - index,
      )
      const shift = pathOffset(t, offset + lane)
      point.x += normal.x * shift
      point.y += normal.y * shift
      return point
    }
    const sourceEdge: ScreenOutline = (point) =>
      source(point) -
      (this.model.route.sourceId.startsWith('preset:') ? 0 : 0.35)
    const targetEdge: ScreenOutline = (point) =>
      target(point) -
      (this.model.route.targetId.startsWith('preset:') ? 0 : 0.35)
    const bounds = (offset: number) =>
      clipPath(sampleCount, (t) => sample(t, offset), sourceEdge, targetEdge)
    if (avoidance > 0 && obstacles.length) {
      const options = new Set([
        this.preferredDetour,
        0,
        ...detourOffsets,
      ])
      let best = Infinity
      for (const offset of options) {
        const { from, to } = bounds(offset)
        if (from >= to) continue
        let cost = 0
        for (let index = 0; index <= sampleCount; index++) {
          const point = sample(
            from + ((to - from) * index) / sampleCount,
            offset,
          )
          for (const outline of obstacles)
            cost += Math.max(0, 2 - outline(point))
          if (point.x < 0 || point.x > width || point.y < 0 || point.y > height)
            cost += 12
          if (cost >= best) break
        }
        if (cost < best) {
          this.preferredDetour = offset
          best = cost
        }
        if (best === 0) break
      }
    } else {
      this.preferredDetour = 0
    }
    const desired = this.preferredDetour * avoidance
    this.targetDetour = desired
    const previous = this.detour ?? desired
    const difference = desired - previous
    const maxStep = 0.08 * delta
    const step = difference * (1 - Math.exp(-delta / 80))
    const detour =
      Math.abs(difference) <= Math.min(0.025, maxStep)
        ? desired
        : previous + MathUtils.clamp(step, -maxStep, maxStep)
    this.detour = detour
    const { from, to } = bounds(detour)
    this.projected =
      this.model.route.sourceId !== this.model.route.targetId && from < to
    this.group.visible = this.projected
    if (!this.projected) return

    const { position, before, after, arcDistance } = this.geometry.attributes
    let length = 0
    this.screen.forEach((screen, index) => {
      const point = sample(
        from + ((to - from) * index) / sampleCount,
        detour,
      )
      screen.x = point.x
      screen.y = point.y
      screen.visible =
        point.x >= 0 &&
        point.x <= width &&
        point.y >= 0 &&
        point.y <= height &&
        Math.abs(point.z) <= 1
      const previous = this.screen[index - 1]
      if (previous)
        length += Math.hypot(screen.x - previous.x, screen.y - previous.y)
      this.distances[index] = length
      arcDistance.setX(index * 2, length)
      arcDistance.setX(index * 2 + 1, length)
      this.points[index]
        .set((2 * point.x) / width - 1, 1 - (2 * point.y) / height, point.z)
        .unproject(camera)
    })
    this.points.forEach((point, index) => {
      const previous = this.points[Math.max(0, index - 1)]
      const next = this.points[Math.min(sampleCount, index + 1)]
      for (let vertex = index * 2; vertex <= index * 2 + 1; vertex++) {
        position.setXYZ(vertex, point.x, point.y, point.z)
        before.setXYZ(vertex, previous.x, previous.y, previous.z)
        after.setXYZ(vertex, next.x, next.y, next.z)
      }
    })
    position.needsUpdate =
      before.needsUpdate =
      after.needsUpdate =
      arcDistance.needsUpdate =
        true
    this.length = Math.max(length, 1)
    this.material.uniforms.viewport.value.set(width, height)
  }

  private fractionAtDistance(target: number) {
    let index = 1
    while (index < sampleCount && this.distances[index] < target) index++
    const across = clamp01(
      (target - this.distances[index - 1]) /
        Math.max(0.0001, this.distances[index] - this.distances[index - 1]),
    )
    return (index - 1 + across) / sampleCount
  }

  private distanceAt(fraction: number) {
    if (fraction < 0) return -1
    if (fraction > 1) return this.length + (fraction - 1) * this.length
    const sample = fraction * sampleCount
    const index = Math.min(sampleCount - 1, Math.floor(sample))
    return (
      this.distances[index] +
      (this.distances[index + 1] - this.distances[index]) * (sample - index)
    )
  }

  anchor(fraction: number, normalOffset = 0) {
    const sample = clamp01(fraction) * sampleCount
    const index = Math.min(sampleCount - 1, Math.floor(sample))
    const a = this.screen[index]
    const b = this.screen[index + 1]
    const across = sample - index
    const tangent = new Vector2(b.x - a.x, b.y - a.y).normalize()
    const x = a.x + (b.x - a.x) * across - tangent.y * normalOffset
    const y = a.y + (b.y - a.y) * across + tangent.x * normalOffset
    return {
      point: {
        x,
        y,
        visible:
          this.projected &&
          (a.visible || b.visible) &&
          x >= 0 &&
          y >= 0 &&
          x <= this.width &&
          y <= this.height,
      },
      tangent,
    }
  }

  hit(x: number, y: number, limit: number) {
    if (!this.projected || this.alpha < 0.06) return limit
    const breakDistance = this.distanceAt(0.72)
    for (let index = 1; index < this.screen.length; index++) {
      const a = this.screen[index - 1]
      const b = this.screen[index]
      const fraction = index / sampleCount
      if (
        fraction < this.min ||
        fraction > this.max ||
        Math.abs(this.distances[index] - breakDistance) < this.gap * 0.5
      )
        continue
      const dx = b.x - a.x
      const dy = b.y - a.y
      const along = clamp01(
        ((x - a.x) * dx + (y - a.y) * dy) / (dx * dx + dy * dy || 1),
      )
      limit = Math.min(
        limit,
        Math.hypot(x - a.x - dx * along, y - a.y - dy * along),
      )
    }
    return limit
  }

  render(
    now: number,
    streamTime: number,
    reduced: boolean,
    palette: TopologyPalette,
    elapsed = 16,
    prefersReducedMotion = reduced,
  ) {
    const { route, presentation, emphasis } = this.model
    const {
      primaryState: state,
      transition,
      waitingCount,
      activeTaskIds,
    } = presentation
    const running = state === 'running' || state === 'starting'
    const handoff = route.relation === 'handoff'
    const resume = route.relation === 'resume'
    const relationColor = palette[route.relation]
    const terminal = terminalState(state)
    const color = (value: RouteState) =>
      value === 'running' || value === 'starting'
        ? relationColor
        : value === 'verifying'
          ? relationColor
          : value === 'cancelling'
            ? palette.cancelled
            : palette[value]
    const progress = transition ? transitionProgress(transition, now) : 1
    const kind = progress < 1 ? transition?.kind : undefined
    const motion = reduced ? undefined : kind
    const age = transition ? Math.max(0, now - transition.at) : 0
    const themeCore = handoff ? palette.handoffCore : palette.core
    const fading = this.focusOpacity.advance(
      emphasis === 'muted',
      elapsed,
      prefersReducedMotion,
    )
    const opacity = this.focusOpacity.value
    const cyclePhase = (offset: number) =>
      MathUtils.euclideanModulo(offset, this.cycle)
    const launched =
      transition?.kind === 'dispatch'
        ? transitionDuration.dispatch
        : transition?.kind === 'dequeue'
          ? 0
          : transition?.kind === 'handoff'
            ? transitionDuration.handoff
            : transition?.kind === 'resumeStart'
              ? transitionDuration.resumeStart
              : undefined
    if (activeTaskIds.length === 0) this.pinnedPhase = false
    else if (activeTaskIds.length > 1) this.pinnedPhase = true
    const useLaunchClock =
      launched !== undefined && activeTaskIds.length === 1 && !this.pinnedPhase
    const clock = useLaunchClock
      ? Math.max(0, age - launched)
      : streamTime + this.phase
    if (useLaunchClock) this.phase = clock - streamTime
    const periodicPhase = cyclePhase(clock)
    const sinceArrival = (phase: number) => cyclePhase(phase - this.travelSpan)
    let arrivalAge = sinceArrival(periodicPhase)
    if (transition && launched !== undefined) {
      const duration = transitionDuration[transition.kind]
      const launchStream =
        transition.kind === 'handoff' || transition.kind === 'resumeStart'
      if (age - arrivalAge < duration) {
        arrivalAge = launchStream ? age - duration * launchArrival : -1
      }
    }
    let head = running && !reduced ? periodicPhase / this.travelSpan : -1
    let min = 0
    let max = 1
    let fade = state === 'verifying' ? 0.35 : 1
    let stroke = color(state)
    let stream = relationColor
    let core = themeCore
    let dash = state === 'queued' || state === 'interrupted' ? 5 : 0
    let source: NodeFeedback | undefined
    let target: NodeFeedback | undefined
    const gap = state === 'failed' ? 14 : state === 'interrupted' ? 10 : 0

    this.markers.count = 0
    const mark = (
      fraction: number,
      style: number,
      tint: string,
      strength: number,
      normal = 0,
      tangentOffset = 0,
    ) => {
      const { point, tangent } = this.anchor(fraction, normal)
      point.x += tangent.x * tangentOffset
      point.y += tangent.y * tangentOffset
      this.markers.add(point, tangent, style, tint, opacity * strength)
    }
    const particles = (
      count: number,
      fraction: number,
      tint: string,
      phase: number,
      direction: number,
    ) => {
      for (let index = 0; index < count; index++) {
        const spread = ((stableHash(route.id + index) % 23) + 7) * phase
        const sideways = ((index % 2) * 2 - 1) * (4 + index * 1.9) * phase
        mark(
          fraction,
          glyph.spark,
          tint,
          (1 - phase) * 0.9,
          sideways,
          spread * direction,
        )
      }
    }

    if (
      (motion === 'dispatch' ||
        motion === 'handoff' ||
        motion === 'resumeStart') &&
      running
    ) {
      const transfer = motion === 'handoff'
      const growth = easeOut((progress - 0.18) / (transfer ? 0.67 : 0.63))
      const flying = clamp01((progress - 0.2) / (launchArrival - 0.2))
      if (activeTaskIds.length === 1) max = Math.max(growth, flying)
      if (transfer || motion === 'resumeStart')
        head = flying > 0 ? this.fractionAtDistance(this.length * flying) : -1
      else if (activeTaskIds.length === 1) head = -1
      if (progress < 0.46)
        source = {
          radius: transfer ? 1.26 - progress * 0.59 : 1.04 + progress * 0.13,
          strength: (1 - progress / 0.46) * opacity,
          color: stream,
        }
      if (!transfer && progress > 0.15 && progress < 0.62) {
        mark(0, glyph.spark, core, 0.9)
        particles(6, 0, stream, (progress - 0.15) / 0.47, 1)
      }
      if (transfer && flying > 0 && flying < 1)
        mark(flying, glyph.diamond, core, 1)
      if (progress > 0.71)
        target = {
          radius:
            1 + (transfer ? 0.35 : 0.22) * clamp01((progress - 0.71) / 0.23),
          strength: (1 - progress) * 3.1 * opacity,
          color: stream,
        }
    } else if (motion === 'dequeue' && running && activeTaskIds.length === 1) {
      dash = 5 * (1 - easeOut(progress))
      head = (progress * transitionDuration.dequeue) / this.travelSpan
    } else if (state === 'waiting') {
      const p = this.fractionAtDistance(
        this.length *
          (motion === 'pause' ? 0.5 + easeOut(progress) * 0.18 : 0.68),
      )
      head = p
      stream = core = palette.waiting
      mark(
        p,
        glyph.pause,
        palette.waiting,
        motion === 'pause' ? easeOut(progress) : 1,
      )
    } else if (transition?.kind === 'unpause' && running && !reduced) {
      const phase = cyclePhase(age - transitionDuration.unpause + this.travelSpan)
      head =
        motion === 'unpause'
          ? this.fractionAtDistance(
              this.length * (0.68 + 0.32 * progress ** 1.8),
            )
          : phase / this.travelSpan
      arrivalAge = age < transitionDuration.unpause ? -1 : sinceArrival(phase)
    }

    if (running && waitingCount)
      mark(
        this.fractionAtDistance(this.length - 14),
        glyph.pause,
        palette.waiting,
        1,
        10,
      )

    if (state === 'succeeded' && !reduced) {
      const arrival = clamp01(progress / 0.36)
      const fallout = clamp01((progress - 0.36) / 0.64)
      head = arrival < 1 ? 0.55 + arrival * 0.45 : -1
      if (arrival < 1) {
        stroke = color('running')
      } else {
        const strength = 1 - fallout
        min = easeOut(fallout)
        fade = strength
        target = {
          radius: 1 + fallout * 0.58,
          secondRadius: 1 + fallout * 0.35,
          strength: strength * opacity,
          color: palette.succeeded,
        }
        mark(1, glyph.spark, palette.succeeded, strength)
        particles(8, 1, palette.succeeded, fallout, -1)
      }
    } else if (motion === 'succeeded' && !terminal && progress >= 0.36) {
      const fallout = clamp01((progress - 0.36) / 0.64)
      const strength = 1 - fallout
      target = {
        radius: 1 + fallout * 0.58,
        secondRadius: 1 + fallout * 0.35,
        strength: strength * opacity,
        color: palette.succeeded,
      }
      mark(1, glyph.spark, palette.succeeded, strength)
      particles(8, 1, palette.succeeded, fallout, -1)
    }

    if (state === 'cancelled' && !reduced) {
      min = easeOut(progress) * 0.5
      max = 1 - min
      fade = 1 - progress
    }
    if (state === 'failed') {
      mark(0.72, glyph.failure, palette.failed, 1)
      if (!reduced && age < 280) {
        particles(4, 0.72, palette.failed, age / 280, -1)
        head = this.fractionAtDistance(this.distanceAt(0.72) - 7)
        stream = core = palette.failed
      }
    } else if (kind === 'failed' && !terminal && !reduced && age < 380) {
      mark(0.72, glyph.failure, palette.failed, (1 - age / 380) * 0.92)
      particles(4, 0.72, palette.failed, age / 380, -1)
    }
    if (state === 'interrupted')
      mark(0.72, glyph.spark, palette.interrupted, 0.75)
    if (
      !reduced &&
      (state === 'failed' || state === 'interrupted') &&
      progress > 0.87
    )
      fade = (1 - progress) / 0.13

    if (route.summaryFlow === 'bypassed') {
      this.markers.count = 0
      stroke = stream = core = palette.cancelled
      dash = 5
      min = 0
      max = 1
      fade = 0.55
      head = -1
      source = target = undefined
    } else if (route.relation === 'context_summary' && state === 'succeeded' && progress === 1) {
      stroke = relationColor
      min = 0
      fade = 0.8
    }
    if (route.summaryFlow === 'original') dash = 0

    if (min < 1 && max === 1 && state !== 'cancelled')
      mark(1, glyph.arrow, stroke, fade)
    const resumeMark = this.fractionAtDistance(this.length * 0.42)
    if (resume && resumeMark >= min && resumeMark <= max)
      mark(resumeMark, glyph.doubleArrow, relationColor, fade)
    const handoffMark = this.fractionAtDistance(this.length * 0.38)
    if (handoff && handoffMark >= min && handoffMark <= max)
      mark(
        handoffMark,
        glyph.hollow,
        state === 'verifying' ? palette.handoff : stroke,
        fade,
      )

    this.markers.sync(this.width, this.height)
    this.alpha = fade * opacity
    this.min = min
    this.max = max
    this.gap = gap
    const { uniforms } = this.material
    uniforms.opacity.value = this.alpha
    uniforms.bodyColor.value.set(stroke)
    uniforms.flowColor.value.set(stream)
    uniforms.coreColor.value.set(core)
    uniforms.width.value = emphasis === 'selected' ? 2.6 : handoff ? 1.9 : 1.8
    uniforms.glowWidth.value = palette.glowWidth
    uniforms.glowOpacity.value = palette.glowOpacity
    uniforms.breakDistance.value = this.distanceAt(0.72)
    uniforms.dashGap.value = dash
    uniforms.minProgress.value = min
    uniforms.maxProgress.value = max
    uniforms.breakWidth.value = gap
    uniforms.headOne.value = this.distanceAt(head)
    uniforms.tailLength.value = resume ? 22 : 26
    const second = this.distanceAt(head) - 14
    uniforms.headTwo.value =
      resume && running && !reduced && second > 0 ? second : -1
    uniforms.pathLength.value = this.length
    uniforms.doubleTail.value = motion === 'handoff' ? 1 : 0
    uniforms.flowStrength.value = state === 'verifying' ? 0 : 1

    const beat =
      running &&
      this.projected &&
      route.targetId.startsWith('preset:') &&
      (!reduced || prefersReducedMotion)
        ? echoBeat(arrivalAge, prefersReducedMotion)
        : undefined
    return {
      source,
      target,
      echo: beat && { ...beat, tint: relationColor, opacity },
      fading,
      moving:
        !reduced &&
        (running ||
          (!!kind &&
            (kind === 'pause' ||
              kind === 'succeeded' ||
              terminal ||
              (kind === 'failed' && age < 380)))),
    }
  }

  dispose() {
    this.echo?.dispose()
    this.geometry.dispose()
    this.material.dispose()
    this.markers.dispose()
    this.group.removeFromParent()
  }
}
