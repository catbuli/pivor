import type { TaskRecord } from '@/bindings'
import { relationForTask } from './model'
import type {
  RouteState,
  RouteTransition,
  TaskMotion,
  TerminalState,
  VisualPhase,
} from './types'

export const terminalTtl = {
  succeeded: 1450,
  failed: 4000,
  interrupted: 4000,
  cancelled: 650,
} satisfies Record<TerminalState, number>

export const transitionDuration = {
  ...terminalTtl,
  dispatch: 780,
  handoff: 1100,
  dequeue: 340,
  pause: 320,
  resumeStart: 600,
  unpause: 420,
}

export const nodeRotationMs = 3200
export const demoDuration = 22_000
export const demoEpoch = Date.UTC(2026, 0, 1)
export const clamp01 = (value: number) => Math.max(0, Math.min(1, value))
export const easeOut = (fraction: number) => 1 - (1 - clamp01(fraction)) ** 3

export type DemoClock = { offset: number; startedAt?: number }

export function demoTimeAt(clock: DemoClock, now: number) {
  return Math.min(
    demoDuration,
    clock.offset +
      (clock.startedAt === undefined ? 0 : Math.max(0, now - clock.startedAt)),
  )
}

export function terminalState(
  state: TaskRecord['state'] | RouteState,
): state is TerminalState {
  return Object.hasOwn(terminalTtl, state)
}

export function transitionProgress(transition: RouteTransition, now: number) {
  return clamp01((now - transition.at) / transitionDuration[transition.kind])
}

export function visualPhase(
  state: TaskRecord['state'],
  motion: TaskMotion,
  verifying: boolean,
  now: number,
): VisualPhase {
  if (terminalState(state)) {
    return motion.finishedAt !== undefined &&
      now < motion.finishedAt + terminalTtl[state]
      ? 'finishing'
      : 'expired'
  }
  if (verifying) return 'verifying'
  if (state === 'waiting_input') return 'paused'
  if (
    motion.transition &&
    ['dispatch', 'handoff', 'resumeStart'].includes(motion.transition.kind) &&
    transitionProgress(motion.transition, now) < 1
  )
    return 'entering'
  return 'steady'
}

export function stableHash(value: string) {
  let hash = 2166136261
  for (let index = 0; index < value.length; index++)
    hash = Math.imul(hash ^ value.charCodeAt(index), 16777619)
  return hash >>> 0
}

export function motionForTask(
  task: TaskRecord,
  previous: TaskRecord | undefined,
  motion: TaskMotion,
  now: number,
  animate: boolean,
): TaskMotion {
  const { state } = task
  if (terminalState(state))
    return {
      ...motion,
      finishedAt: now,
      transition: { kind: state, at: now },
    }
  if (!animate) return motion
  const relation = relationForTask(task)
  const launch = relation === 'resume'
    ? 'resumeStart'
    : relation === 'context_summary' ? 'handoff' : relation
  if (!previous) {
    return {
      enteredAt: now,
      transition: state !== 'queued' ? { kind: launch, at: now } : undefined,
    }
  }
  if (state === previous.state) return motion
  const executing = state === 'running' || state === 'starting'
  const kind =
    state === 'waiting_input'
      ? 'pause'
      : executing && previous.state === 'waiting_input'
        ? 'unpause'
        : executing && previous.state === 'queued'
          ? launch === 'dispatch'
            ? 'dequeue'
            : launch
          : undefined
  return kind ? { ...motion, transition: { kind, at: now } } : motion
}

export function formatTopologyTime(milliseconds: number) {
  const seconds = Math.floor(Math.max(0, milliseconds) / 1000)
  return [Math.floor(seconds / 60), seconds % 60]
    .map((value) => String(value).padStart(2, '0'))
    .join(':')
}
export class FocusOpacity {
  value = 1
  private from = 1
  private target = 1
  private elapsed = 0

  advance(muted: boolean, elapsed: number, reduced: boolean) {
    const target = muted ? 0.29 : 1
    if (target !== this.target) {
      this.from = this.value
      this.target = target
      this.elapsed = 0
    }
    if (this.value === target) return false
    this.elapsed += elapsed
    const progress = reduced ? 1 : Math.min(1, this.elapsed / 140)
    this.value =
      progress === 1
        ? target
        : this.from + (target - this.from) * progress ** 2 * (3 - 2 * progress)
    return true
  }
}
