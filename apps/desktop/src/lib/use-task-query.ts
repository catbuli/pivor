import { useEffect, useRef, useState } from 'react'
import { errorMessage } from '@/api'
import {
  startTaskQueryRefresh,
  type TaskQueryUpdates,
} from '@/lib/task-updates'

export function useTaskQuery<T>(
  load: () => Promise<T>,
  refreshKey: number,
  updates: TaskQueryUpdates = 'poll',
) {
  const [result, setResult] = useState<{
    load: () => Promise<T>
    value: T
  } | null>(null)
  const [error, setError] = useState('')
  const [loading, setLoading] = useState(true)
  const refresh = useRef<(() => void) | null>(null)
  const previousRefreshKey = useRef(refreshKey)
  const mode = typeof updates === 'string' ? updates : null
  const taskId =
    typeof updates === 'object' && 'taskId' in updates
      ? updates.taskId
      : undefined
  const sessionId =
    typeof updates === 'object' && 'sessionId' in updates
      ? updates.sessionId
      : undefined
  const kind =
    typeof updates === 'object' && 'kind' in updates ? updates.kind : undefined

  useEffect(() => {
    setError('')
    setLoading(true)

    const query = startTaskQueryRefresh(
      load,
      mode ??
        (taskId !== undefined
          ? { taskId }
          : kind
            ? { kind }
            : { sessionId: sessionId ?? '' }),
      {
        onResult: (value) => {
          setResult({ load, value })
          setError('')
        },
        onError: (error) => setError(errorMessage(error)),
        onIdle: () => setLoading(false),
      },
    )

    refresh.current = () => {
      setLoading(true)
      query.refresh()
    }
    return () => {
      refresh.current = null
      query.stop()
    }
  }, [load, mode, taskId, sessionId, kind])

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
