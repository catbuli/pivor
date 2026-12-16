import type { TaskActivitySummary, TaskRecord } from '@/bindings'

export const failureWindow = 24 * 60 * 60 * 1000
const dismissedKey = 'pivor.dismissedDashboardAlerts'
const dismissedLimit = 100

export type DashboardAlert = 'stop' | 'failure'
export type TaskTarget = Pick<TaskRecord, 'id' | 'session_id'> & {
  kind?: TaskRecord['kind']
  alert?: DashboardAlert
}

export function dashboardAlerts(
  recent: TaskActivitySummary[],
  active: Pick<TaskRecord, 'id' | 'session_id' | 'kind'>[],
  dismissed: string[],
  now: number,
) {
  const seen = new Set(
    active
      .filter((task) => task.kind !== 'context_summary')
      .map((task) => task.session_id || task.id),
  )
  return recent
    .filter((task) => {
      if (task.kind === 'context_summary') return false
      const session = task.session_id || task.id
      if (seen.has(session)) return false
      seen.add(session)
      if (dismissed.includes(task.id)) return false
      return (
        task.stop_unconfirmed === true ||
        (task.state === 'failed' &&
          Date.parse(task.updated_at) > now - failureWindow)
      )
    })
    .sort(
      (a, b) =>
        Number(!!b.stop_unconfirmed) - Number(!!a.stop_unconfirmed) ||
        Date.parse(b.updated_at) - Date.parse(a.updated_at),
    )
}

export function readDismissedAlerts(): string[] {
  try {
    const ids = JSON.parse(localStorage.getItem(dismissedKey) ?? '[]')
    if (Array.isArray(ids))
      return ids.filter((id) => typeof id === 'string').slice(-dismissedLimit)
  } catch {}
  return []
}

export function dismissAlert(id: string, dismissed = readDismissedAlerts()) {
  const next = [...dismissed, id].slice(-dismissedLimit)
  try {
    localStorage.setItem(dismissedKey, JSON.stringify(next))
  } catch {}
  return next
}
