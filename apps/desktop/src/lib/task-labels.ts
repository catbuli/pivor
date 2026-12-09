import { getLocale, translate, type MessageKey } from '@/i18n/locale'
import type { TaskRecord, TaskState } from '@/bindings'

const taskStateLabels: Record<TaskState, MessageKey> = {
  queued: 'taskState.queued',
  starting: 'taskState.starting',
  running: 'taskState.running',
  cancelling: 'taskState.cancelling',
  succeeded: 'taskState.succeeded',
  failed: 'taskState.failed',
  cancelled: 'taskState.cancelled',
  interrupted: 'taskState.interrupted',
}

export function taskStateName(state: TaskState) {
  return translate(taskStateLabels[state])
}

export const isTaskActive = (state: TaskState) =>
  ['queued', 'starting', 'running', 'cancelling'].includes(state)

export function taskTime(value: string) {
  return new Date(value).toLocaleString(getLocale(), {
    year: 'numeric',
    month: 'numeric',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  })
}

export const taskStateTones = {
  queued: 'warning',
  starting: 'info',
  running: 'info',
  cancelling: 'warning',
  succeeded: 'success',
  failed: 'danger',
  cancelled: 'muted',
  interrupted: 'danger',
} as const

function pathParts(path: string) {
  return path.split(/[/\\]+/).filter(Boolean)
}

export function pathName(path: string) {
  return pathParts(path).at(-1) ?? path
}

export function shortPath(path: string, levels = 2) {
  const parts = pathParts(path)
  return parts.length > levels ? `…/${parts.slice(-levels).join('/')}` : path
}

export function relativeTaskTime(value: string, now: number) {
  const minutes = Math.max(0, Math.floor((now - Date.parse(value)) / 60000))
  if (minutes < 1) return translate('time.justNow')
  const relative = new Intl.RelativeTimeFormat(getLocale(), { style: 'short' })
  if (minutes < 60) return relative.format(-minutes, 'minute')
  const hours = Math.floor(minutes / 60)
  if (hours < 24) return relative.format(-hours, 'hour')
  const days = Math.floor(hours / 24)
  if (days < 7) return relative.format(-days, 'day')
  return new Date(value).toLocaleDateString(getLocale())
}

export function sortActiveTasks(tasks: TaskRecord[]) {
  return tasks
    .filter((task) => isTaskActive(task.state))
    .sort((left, right) => {
      if (left.state === 'queued' && right.state === 'queued') {
        return (
          (left.queue_position ?? Infinity) -
            (right.queue_position ?? Infinity) ||
          left.created_at.localeCompare(right.created_at)
        )
      }
      if (left.state === 'queued') return 1
      if (right.state === 'queued') return -1
      return left.created_at.localeCompare(right.created_at)
    })
}
