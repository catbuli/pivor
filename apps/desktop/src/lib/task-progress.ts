import { translate } from '@/i18n/locale'
import { isTaskActive } from '@/lib/task-labels'
import type { CliId, ExecutionStep, TaskEvent, TaskRecord } from '@/bindings'

export function inactivityDuration(seconds: number) {
  if (seconds % 3600 === 0)
    return translate('time.hours', { hours: seconds / 3600 })
  if (seconds % 60 === 0)
    return translate('time.minutes', { minutes: seconds / 60 })
  return translate('time.seconds', { seconds })
}

export function duration(milliseconds: number) {
  const seconds = Math.max(0, Math.floor(milliseconds / 1000))
  if (seconds < 60) return translate('time.seconds', { seconds })
  if (seconds < 3600)
    return translate('time.minutesSeconds', {
      minutes: Math.floor(seconds / 60),
      seconds: seconds % 60,
    })
  return translate('time.hoursMinutes', {
    hours: Math.floor(seconds / 3600),
    minutes: Math.floor((seconds % 3600) / 60),
  })
}

export function elapsed(task: TaskRecord, now: number) {
  if (task.state === 'queued') {
    const time = duration(now - Date.parse(task.created_at))
    const description = task.queue_position
      ? translate('progress.queuePosition', {
          position: task.queue_position,
          time,
        })
      : translate('progress.queueWaiting', { time })
    return { label: time, description }
  }
  if (!task.started_at || (!task.finished_at && !isTaskActive(task.state)))
    return { label: null, description: translate('progress.noRunTime') }
  const end = task.finished_at ? Date.parse(task.finished_at) : now
  const time = duration(end - Date.parse(task.started_at))
  const description = translate(
    task.finished_at ? 'progress.runTime' : 'progress.runningFor',
    { time },
  )
  return { label: task.finished_at ? description : time, description }
}

export function hasLiveElapsed(task: TaskRecord) {
  return (
    task.state === 'queued' ||
    (isTaskActive(task.state) && !!task.started_at && !task.finished_at)
  )
}

type TimelineStep = Pick<
  ExecutionStep,
  'title' | 'state' | 'kind' | 'detail' | 'exit_code'
> & {
  key: string
  firstTime: string | null
  lastTime: string | null
  events: TaskEvent[]
}

const placeholderTitles = new Set([
  'Tool running',
  'Tool result',
  'Call tool: Unnamed tool',
  'No command provided',
  'Editing files',
  'MCP / Unnamed tool',
])

export function isProgressEvent(event: TaskEvent, cliId?: CliId) {
  if (cliId !== 'zcode') return true
  switch (event.kind) {
    case 'model.streaming':
    case 'session.updated':
      return event.steps?.some((step) => step.kind !== 'message') ?? false
    case 'message.upserted':
    case 'session.titleUpdated':
      return false
    default:
      return true
  }
}

export function taskTimeline(events: TaskEvent[], cliId?: CliId) {
  const timeline = new Map<string, TimelineStep>()
  const hasTurnEnd =
    cliId === 'zcode' &&
    events.some(
      ({ kind }) => kind === 'turn.completed' || kind === 'turn.failed',
    )
  for (const event of events) {
    if (
      !isProgressEvent(event, cliId) ||
      (hasTurnEnd && event.kind === 'result')
    )
      continue
    const stderr = event.kind === 'stderr'
    const eventKey =
      cliId === 'zcode' && stderr ? 'stderr' : `event:${event.sequence}`
    const steps: ExecutionStep[] = event.steps?.length
      ? event.steps
      : [
          {
            id: null,
            title: stderr
              ? translate('progress.stderr')
              : translate('progress.event', { kind: event.kind }),
            state: 'information' as const,
          },
        ]
    for (const [index, step] of steps.entries()) {
      const key = step.id ? `step:${step.id}` : `${eventKey}:${index}`
      const previous = timeline.get(key)
      if (previous) {
        if (
          placeholderTitles.has(previous.title) &&
          !placeholderTitles.has(step.title)
        ) {
          previous.title = step.title
        }
        previous.state = step.state
        previous.kind = step.kind ?? previous.kind
        previous.detail = step.detail ?? previous.detail
        previous.exit_code = step.exit_code ?? previous.exit_code
        previous.lastTime = event.occurred_at
        previous.events.push(event)
      } else {
        timeline.set(key, {
          key,
          title: step.title,
          state: step.state,
          kind: step.kind,
          detail: step.detail,
          exit_code: step.exit_code,
          firstTime: event.occurred_at,
          lastTime: event.occurred_at,
          events: [event],
        })
      }
    }
  }
  const firstSequence = events[0]?.sequence ?? 1
  return {
    timeline: [...timeline.values()],
    omittedCount: Math.max(0, firstSequence - 1),
  }
}

export function commandExitCode(step: TimelineStep) {
  if (
    step.kind === 'command' &&
    step.state === 'failed' &&
    step.exit_code != null &&
    step.exit_code !== 0
  ) {
    return step.exit_code
  }
  return null
}
