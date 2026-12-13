import { useEffect, useRef, useState } from 'react'
import { errorMessage } from '@/api'
import { observeTaskUpdates, taskPollInterval } from '@/lib/task-updates'

type QueryUpdates =
  | 'poll'
  | 'all'
  | 'state'
  | 'manual'
  | { taskId: string }
  | { sessionId: string }

export function useTaskQuery<T>(
  load: () => Promise<T>,
  refreshKey: number,
  updates: QueryUpdates = 'poll',
) {
  const [result, setResult] = useState<{
    load: () => Promise<T>
    value: T
  } | null>(null)
  const [error, setError] = useState('')
  const [loading, setLoading] = useState(true)
  const refresh = useRef<(() => void) | null>(null)
  const previousRefreshKey = useRef(refreshKey)
  const manual = updates === 'manual'
  const all = updates === 'all'
  const stateChanges = updates === 'state'
  const taskId =
    typeof updates === 'object' && 'taskId' in updates ? updates.taskId : null
  const sessionId =
    typeof updates === 'object' && 'sessionId' in updates
      ? updates.sessionId
      : null

  useEffect(() => {
    let active = true
    let pending = false
    let queued = false
    let timeout: ReturnType<typeof setTimeout> | undefined
    let interval: ReturnType<typeof setInterval> | undefined
    setError('')
    setLoading(true)

    const update = async () => {
      if (pending) {
        queued = true
        return
      }
      pending = true
      do {
        queued = false
        try {
          const result = await load()
          if (active) {
            setResult({ load, value: result })
            setError('')
          }
        } catch (error) {
          if (active) setError(errorMessage(error))
        }
      } while (active && queued)
      pending = false
      if (active) setLoading(false)
    }
    const rearm = () => {
      clearInterval(interval)
      interval = setInterval(() => void update(), taskPollInterval())
    }

    refresh.current = () => {
      setLoading(true)
      void update()
    }
    void update()
    const stop = manual
      ? undefined
      : observeTaskUpdates((_, event) => {
          if (!event) rearm()
          if (
            event &&
            !all &&
            !(stateChanges && event.sequence == null) &&
            event.task_id !== taskId &&
            event.session_id !== sessionId
          )
            return
          timeout ??= setTimeout(() => {
            timeout = undefined
            void update()
          }, 200)
        })
    if (!manual) rearm()
    return () => {
      active = false
      refresh.current = null
      stop?.()
      clearTimeout(timeout)
      clearInterval(interval)
    }
  }, [load, manual, all, stateChanges, taskId, sessionId])

  useEffect(() => {
    if (previousRefreshKey.current !== refreshKey) {
      previousRefreshKey.current = refreshKey
      refresh.current?.()
    }
  }, [refreshKey])

  return {
    value: result?.load === load ? result.value : null,
    previousValue: result?.value ?? null,
    error,
    loading,
    retry: () => refresh.current?.(),
  }
}
