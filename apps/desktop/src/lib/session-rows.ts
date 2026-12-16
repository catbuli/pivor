import type {
  ListSessionsRequest,
  SessionDetail,
  SessionSummary,
  TaskRecord,
} from '@/bindings'
import { isTaskActive, sortActiveTasks } from '@/lib/task-labels'

export type Filters = Pick<
  ListSessionsRequest,
  'cli_id' | 'agent_id' | 'cwd' | 'query'
>
export type StatusFilter = 'all' | 'active'

export function sessionRows(
  tasks: TaskRecord[],
  summaries: SessionSummary[],
  details: SessionDetail[],
  filters: Filters,
  navigationSession: SessionSummary | null,
) {
  const active = sortActiveTasks(tasks)
  const activeIds = new Set(active.map((task) => task.session_id))
  const page = new Map(summaries.map((session) => [session.id, session]))
  const resumed = new Map(details.map((detail) => [detail.session.id, detail]))
  const hasFilters = !!(
    filters.cli_id ||
    filters.agent_id ||
    filters.cwd ||
    filters.query
  )
  const query = filters.query?.toLowerCase()
  const activeRows = active.filter((task) => {
    if (page.has(task.session_id)) return true
    if (filters.cli_id && task.cli_id !== filters.cli_id) return false
    if (filters.agent_id) {
      const sessionAgentId = resumed.get(task.session_id)?.session.agent_id
      if (task.agent_id !== filters.agent_id && sessionAgentId !== filters.agent_id)
        return false
    }
    if (filters.cwd && task.cwd !== filters.cwd) return false
    if (!query) return true
    const first = task.parent_task_id
      ? resumed.get(task.session_id)?.tasks[0]?.prompt_preview
      : task.prompt
    return first?.toLowerCase().includes(query)
  })
  const historyRows = summaries.filter(
    (session) => !activeIds.has(session.id) && !isTaskActive(session.state),
  )
  if (
    navigationSession &&
    !hasFilters &&
    !activeIds.has(navigationSession.id) &&
    !page.has(navigationSession.id)
  ) {
    historyRows.unshift(navigationSession)
  }
  const summaryFor = (task: TaskRecord) =>
    page.get(task.session_id) ?? resumed.get(task.session_id)?.session
  return { activeRows, historyRows, hasFilters, summaryFor }
}
