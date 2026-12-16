import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { api, errorMessage } from '@/api'
import type { GetSessionRequest, SessionDetail, TaskRecord } from '@/bindings'
import { isPageVisible } from '@/lib/page-visibility'
import { observeTaskEvents, startTaskQueryRefresh } from '@/lib/task-updates'
import { linkedSummaryIds } from './model'
import {
  motionForTask,
  terminalState,
  terminalTtl,
  visualPhase,
} from './motion'
import type { TaskLayer, TaskMotion } from './types'

export type RunObservation = {
  task: TaskRecord
  motion: TaskMotion
  verifying?: boolean
  terminalEvent?: boolean
}

export type RunObservations = {
  entries: ReadonlyMap<string, RunObservation>
  retired: ReadonlyMap<string, number>
}

function retire(
  id: string,
  entries: Map<string, RunObservation>,
  retired: Map<string, number>,
  now: number,
) {
  entries.delete(id)
  retired.set(id, now + 60_000)
  if (retired.size > 128) {
    const earliest = retired.keys().next()
    if (!earliest.done) retired.delete(earliest.value)
  }
}

function expiredEntries(state: RunObservations, now: number) {
  const entries = new Map(state.entries)
  const retired = new Map(state.retired)
  for (const [id, expiry] of retired) if (expiry <= now) retired.delete(id)
  for (const [id, { task, motion, verifying }] of entries) {
    if (visualPhase(task.state, motion, !!verifying, now) === 'expired')
      retire(id, entries, retired, now)
  }
  return { entries, retired }
}

export function emptyObservations(): RunObservations {
  return { entries: new Map(), retired: new Map() }
}

function newerRound(task: TaskRecord, other: TaskRecord) {
  return (
    task.id !== other.id &&
    task.session_id === other.session_id &&
    (task.parent_task_id === other.id ||
      (task.created_at ?? '') > (other.created_at ?? ''))
  )
}

export function reconcileTaskList(
  previous: RunObservations,
  tasks: TaskRecord[],
  now: number,
  animate: boolean,
): RunObservations {
  const { entries, retired } = expiredEntries(previous, now)
  const incoming = new Set(
    tasks.filter((task) => !terminalState(task.state)).map(({ id }) => id),
  )
  const known = [
    ...tasks.filter((task) => !terminalState(task.state)),
    ...[...entries.values()].map(({ task }) => task),
  ]
  for (const [id, entry] of entries) {
    if (known.some((task) => newerRound(task, entry.task))) {
      retire(id, entries, retired, now)
    } else if (!terminalState(entry.task.state) && !incoming.has(id)) {
      entries.set(id, { ...entry, verifying: true })
    }
  }
  for (const task of tasks) {
    const entry = entries.get(task.id)
    if (retired.has(task.id) || (entry && terminalState(entry.task.state)))
      continue
    if (known.some((other) => newerRound(other, task))) {
      retire(task.id, entries, retired, now)
      continue
    }
    if (terminalState(task.state)) {
      if (entry) entries.set(task.id, { ...entry, verifying: true })
      continue
    }
    if (entry && task.updated_at < entry.task.updated_at) continue
    entries.set(task.id, {
      task,
      motion: motionForTask(
        task,
        entry?.task,
        entry?.motion ?? {},
        now,
        animate,
      ),
      verifying: entry?.terminalEvent,
      terminalEvent: entry?.terminalEvent,
    })
  }
  return { entries, retired }
}

export function markTaskDeparture(
  previous: RunObservations,
  id: string,
): RunObservations {
  const entry = previous.entries.get(id)
  if (!entry || entry.terminalEvent || terminalState(entry.task.state))
    return previous
  return {
    ...previous,
    entries: new Map(previous.entries).set(id, {
      ...entry,
      verifying: true,
      terminalEvent: true,
    }),
  }
}

export function confirmTaskResult(
  previous: RunObservations,
  task: TaskRecord,
  now: number,
): RunObservations {
  const entry = previous.entries.get(task.id)
  if (
    !entry ||
    !entry.verifying ||
    task.session_id !== entry.task.session_id ||
    task.updated_at < entry.task.updated_at ||
    !terminalState(task.state) ||
    terminalState(entry.task.state)
  )
    return previous
  return {
    ...previous,
    entries: new Map(previous.entries).set(task.id, {
      task: { ...task, output: '' },
      motion: motionForTask(task, entry.task, entry.motion, now, true),
    }),
  }
}

export function taskLayer(
  observations: ReadonlyMap<string, RunObservation>,
  now: number,
): TaskLayer {
  const records: TaskRecord[] = []
  const motion = new Map<string, TaskMotion>()
  const verifying = new Set<string>()
  for (const [id, entry] of observations) {
    const phase = visualPhase(
      entry.task.state,
      entry.motion,
      !!entry.verifying,
      now,
    )
    if (phase === 'expired') continue
    records.push(entry.task)
    motion.set(id, entry.motion)
    if (phase === 'verifying') verifying.add(id)
  }
  return { records, motion, verifying }
}

function nextExpiry(observations: RunObservations) {
  let next = Infinity
  for (const { task, motion } of observations.entries.values()) {
    if (terminalState(task.state) && motion.finishedAt !== undefined)
      next = Math.min(next, motion.finishedAt + terminalTtl[task.state])
  }
  for (const expiry of observations.retired.values())
    next = Math.min(next, expiry)
  return next
}

export function useLiveTopology(
  tasks: TaskRecord[] | null,
  instanceId?: string,
) {
  const initialized = useRef(tasks !== null)
  const instance = useRef(instanceId)
  const previousTasks = useRef(tasks)
  const [observations, setObservations] = useState(() =>
    reconcileTaskList(emptyObservations(), tasks ?? [], Date.now(), false),
  )

  useLayoutEffect(() => {
    const changed =
      !!instanceId && !!instance.current && instance.current !== instanceId
    const changedList = previousTasks.current !== tasks
    previousTasks.current = tasks
    if (instanceId) instance.current = instanceId
    if (!changed && !changedList) return
    const animate = initialized.current && isPageVisible()
    if (changed) initialized.current = false
    const current = changed && !changedList ? null : tasks
    if (current) initialized.current = true
    const now = Date.now()
    if (current || changed)
      setObservations((previous) =>
        reconcileTaskList(
          changed ? emptyObservations() : previous,
          current ?? [],
          now,
          animate && !changed,
        ),
      )
  }, [tasks, instanceId])

  useEffect(
    () =>
      observeTaskEvents((event) => {
        if (terminalState(event.state))
          setObservations((previous) =>
            markTaskDeparture(previous, event.task_id),
          )
      }),
    [],
  )

  const expiry = nextExpiry(observations)
  useEffect(() => {
    if (!Number.isFinite(expiry)) return
    const timer = setTimeout(
      () =>
        setObservations((previous) =>
          expiredEntries(previous, Math.max(expiry, Date.now())),
        ),
      Math.max(0, expiry - Date.now()),
    )
    return () => clearTimeout(timer)
  }, [expiry])

  const confirm = useCallback((task: TaskRecord) => {
    const now = Date.now()
    setObservations((previous) => confirmTaskResult(previous, task, now))
  }, [])

  const forget = useCallback((id: string) => {
    setObservations((previous) => {
      if (!previous.entries.get(id)?.verifying) return previous
      const entries = new Map(previous.entries)
      const retired = new Map(previous.retired)
      retire(id, entries, retired, Date.now())
      return { entries, retired }
    })
  }, [])

  return { observations, confirm, forget }
}

type TaskDetail = { task?: TaskRecord; error?: string }
type DetailQuery = ReturnType<typeof startTaskQueryRefresh<TaskRecord>>

export function withSummarySnapshots(
  layer: TaskLayer,
  details: ReadonlyMap<string, TaskDetail>,
): TaskLayer {
  const records = new Map(layer.records.map((task) => [task.id, task]))
  for (const id of linkedSummaryIds(layer.records)) {
    const task = details.get(id)?.task
    const observed = records.get(id)
    if (
      task?.kind === 'context_summary' &&
      (!observed ||
        task.updated_at > observed.updated_at ||
        (task.updated_at === observed.updated_at && terminalState(task.state)))
    )
      records.set(id, task)
  }
  return { ...layer, records: [...records.values()] }
}

export function useTopologyDetails(
  ids: ReadonlySet<string>,
  verifying: ReadonlySet<string>,
  retainedId: string | undefined,
  confirm: (task: TaskRecord) => void,
  forget: (id: string) => void,
) {
  const queries = useRef(new Map<string, DetailQuery>())
  const verificationStarted = useRef<ReadonlySet<string>>(new Set())
  const [details, setDetails] = useState(new Map<string, TaskDetail>())

  useLayoutEffect(() => {
    const active = queries.current
    return () => {
      for (const query of active.values()) query.stop()
      active.clear()
      verificationStarted.current = new Set()
    }
  }, [])

  useLayoutEffect(() => {
    const active = queries.current
    const removed: string[] = []
    for (const [id, query] of active) {
      if (ids.has(id)) continue
      query.stop()
      active.delete(id)
      if (id !== retainedId) removed.push(id)
    }
    for (const id of details.keys()) {
      if (!ids.has(id) && id !== retainedId && !removed.includes(id))
        removed.push(id)
    }
    if (removed.length) {
      setDetails((previous) => {
        const next = new Map(previous)
        for (const id of removed) next.delete(id)
        return next
      })
    }
    for (const id of ids) {
      const existing = active.get(id)
      if (existing) {
        if (verifying.has(id) && !verificationStarted.current.has(id))
          existing.refresh()
        continue
      }
      active.set(
        id,
        startTaskQueryRefresh(
          () => api.task(id),
          { taskId: id },
          {
            onResult: (task) => {
              confirm(task)
              setDetails((previous) => new Map(previous).set(id, { task }))
            },
            onError: (error) => {
              if (
                (error as { code?: string } | null)?.code === 'task_not_found'
              )
                forget(id)
              setDetails((previous) =>
                new Map(previous).set(id, {
                  task: previous.get(id)?.task,
                  error: errorMessage(error),
                }),
              )
            },
            onIdle: () => {},
          },
        ),
      )
    }
    verificationStarted.current = verifying
  }, [ids, verifying, retainedId, confirm, forget, details])

  return { details, retry: (id: string) => queries.current.get(id)?.refresh() }
}

export async function findSessionTurn(
  sessionId: string,
  taskId: string,
  fetchPage: (request: GetSessionRequest) => Promise<SessionDetail>,
  current = () => true,
) {
  let cursor: string | null = null
  let count = 0
  do {
    const page = await fetchPage({ session_id: sessionId, cursor, limit: 20 })
    if (!current() || page.session.id !== sessionId) return
    if (page.session.latest_task_id === taskId) return page.session.task_count
    const index = page.tasks.findIndex(({ id }) => id === taskId)
    if (index >= 0) return count + index + 1
    count += page.tasks.length
    cursor = page.next_cursor
  } while (cursor !== null && current())
}

export function useTopologyTurn(task?: TaskRecord, instanceId?: string) {
  const cache = useRef(new Map<string, number>())
  const [result, setResult] = useState<{
    key: string
    turn?: number
    error?: string
    loading?: boolean
  }>()
  const [attempt, setAttempt] = useState(0)
  const sessionId = task?.session_id
  const taskId = task?.id
  const kind = task?.kind
  const key = JSON.stringify([instanceId, sessionId, taskId])
  const cached = cache.current.get(key)
  useEffect(() => {
    if (!sessionId || !taskId || cached !== undefined) return
    let current = true
    setResult({ key, loading: true })
    void findSessionTurn(
      sessionId,
      taskId,
      (request) => api.session(request, kind),
      () => current,
    ).then(
      (turn) => {
        if (!current) return
        if (turn !== undefined) cache.current.set(key, turn)
        setResult({ key, turn })
      },
      (error) => {
        if (current) setResult({ key, error: errorMessage(error) })
      },
    )
    return () => {
      current = false
    }
  }, [sessionId, taskId, kind, key, cached, attempt])
  return {
    turn: cached ?? (result?.key === key ? result.turn : undefined),
    loading:
      !!taskId &&
      cached === undefined &&
      (result?.key !== key || !!result.loading),
    error: result?.key === key ? result.error : undefined,
    retry: () => setAttempt((value) => value + 1),
  }
}
