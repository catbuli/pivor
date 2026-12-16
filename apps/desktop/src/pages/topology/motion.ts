import type { TaskRecord } from '@/bindings'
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

const transitionDuration = {
  ...terminalTtl,
  dispatch: 780,
  handoff: 1100,
  dequeue: 340,
  pause: 320,
  resume: 420,
}

export const focusHoldMs = 4000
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
    ['dispatch', 'handoff'].includes(motion.transition.kind) &&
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
  const { state, id } = task
  if (terminalState(state))
    return {
      ...motion,
      finishedAt: now,
      transition: { kind: state, at: now, taskId: id },
    }
  if (!animate) return motion
  if (!previous) {
    const kind =
      state === 'queued'
        ? undefined
        : task.handoff && !task.parent_task_id
          ? 'handoff'
          : 'dispatch'
    return { enteredAt: now, transition: kind && { kind, at: now, taskId: id } }
  }
  if (state === previous.state) return motion
  const executing = state === 'running' || state === 'starting'
  const kind =
    state === 'waiting_input'
      ? 'pause'
      : executing && previous.state === 'waiting_input'
        ? 'resume'
        : executing && previous.state === 'queued'
          ? task.handoff && !task.parent_task_id
            ? 'handoff'
            : 'dequeue'
          : undefined
  return kind
    ? { ...motion, transition: { kind, at: now, taskId: id } }
    : motion
}

export function formatTopologyTime(milliseconds: number) {
  const seconds = Math.floor(Math.max(0, milliseconds) / 1000)
  return [Math.floor(seconds / 60), seconds % 60]
    .map((value) => String(value).padStart(2, '0'))
    .join(':')
}
