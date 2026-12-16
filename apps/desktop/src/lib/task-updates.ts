import { subscribeTaskStream } from '@/api'
import type { TaskKind, TaskStreamEvent } from '@/bindings'
import { isPageVisible, observePageVisibility } from '@/lib/page-visibility'

type Observer = (event?: TaskStreamEvent) => void

const observers = new Set<Observer>()
let connected = false

export function observeTaskEvents(observer: (event: TaskStreamEvent) => void) {
  const onUpdate: Observer = (event) => {
    if (event) observer(event)
  }
  observers.add(onUpdate)
  return () => {
    observers.delete(onUpdate)
  }
}

function taskPollInterval() {
  return connected ? 20_000 : 4_000
}

export type TaskQueryUpdates =
  | 'poll'
  | 'active'
  | 'state'
  | 'manual'
  | { taskId: string }
  | { sessionId: string }
  | { kind: TaskKind }

export function eventRefreshDelay(
  updates: TaskQueryUpdates,
  event: TaskStreamEvent,
) {
  if (typeof updates === 'object') {
    if ('taskId' in updates)
      return event.task_id === updates.taskId ? 200 : null
    if ('kind' in updates)
      return (event.kind ?? 'standard') === updates.kind &&
        event.sequence == null
        ? 200
        : null
    return event.session_id === updates.sessionId && event.sequence == null
      ? 200
      : null
  }
  if (updates === 'active') return event.sequence == null ? 200 : 2000
  if (updates === 'state' && event.sequence == null) return 200
  return null
}

export function observeTaskRefresh(
  refresh: () => void,
  updates: TaskQueryUpdates,
  onPause?: () => void,
  checkingVersions = false,
) {
  if (updates === 'manual') return () => {}

  let timeout: ReturnType<typeof setTimeout> | undefined
  let due = Infinity
  const pollDelay = () => (checkingVersions ? 1000 : taskPollInterval())
  const schedule = (delay: number) => {
    const nextDue = Date.now() + delay
    if (nextDue >= due) return
    clearTimeout(timeout)
    due = nextDue
    timeout = setTimeout(() => {
      due = Infinity
      if (!isPageVisible()) return
      schedule(pollDelay())
      refresh()
    }, delay)
  }
  const onUpdate: Observer = (event) => {
    if (!isPageVisible()) return
    const delay = event ? eventRefreshDelay(updates, event) : 200
    if (delay !== null) schedule(delay)
  }
  observers.add(onUpdate)
  const stopVisibility = observePageVisibility((visible) => {
    if (visible) {
      schedule(200)
    } else {
      clearTimeout(timeout)
      due = Infinity
      onPause?.()
    }
  })
  if (isPageVisible()) schedule(pollDelay())
  return () => {
    observers.delete(onUpdate)
    stopVisibility()
    clearTimeout(timeout)
  }
}

export function startTaskQueryRefresh<T>(
  load: () => Promise<T>,
  updates: TaskQueryUpdates,
  callbacks: {
    onResult: (result: T) => void
    onError: (error: unknown) => void
    onIdle: () => void
  },
) {
  let active = true
  let pending = false
  let queued: 'manual' | 'automatic' | undefined
  const update = async (source: 'manual' | 'automatic') => {
    if (!active) return
    if (pending) {
      if (source === 'manual' || !queued) queued = source
      return
    }
    pending = true
    do {
      queued = undefined
      try {
        const result = await load()
        if (active) callbacks.onResult(result)
      } catch (error) {
        if (active) callbacks.onError(error)
      }
    } while (active && queued)
    pending = false
    if (active) callbacks.onIdle()
  }
  const stop = observeTaskRefresh(
    () => void update('automatic'),
    updates,
    () => {
      if (queued === 'automatic') queued = undefined
    },
  )
  const refresh = () => void update('manual')
  queueMicrotask(() => {
    if (!pending) refresh()
  })
  return {
    refresh,
    stop: () => {
      active = false
      queued = undefined
      stop()
    },
  }
}

export function startTaskUpdates(onNotice: (event: TaskStreamEvent) => void) {
  function setConnected(next: boolean) {
    if (connected === next) return
    connected = next
    for (const observer of observers) observer()
  }

  const close = subscribeTaskStream((event) => {
    if (event.notice) {
      onNotice(event)
      return
    }
    for (const observer of observers) observer(event)
  }, setConnected)
  return () => {
    close()
    setConnected(false)
  }
}
