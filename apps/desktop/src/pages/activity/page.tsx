import { useI18n } from '@/i18n'
import {
  useCallback,
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
  type ReactNode,
  type Ref,
} from 'react'
import { Activity, ArrowLeft, Search, Terminal, Monitor } from 'lucide-react'
import { api } from '@/api'
import type {
  AgentConfig,
  CliAccountAuth,
  CliId,
  SessionSummary,
  TaskRecord,
  TaskKind,
} from '@/bindings'
import { EmptyState } from '@/ui/components/empty-state'
import { PageHeader } from '@/components/shared/page-header'
import { PageShell } from '@/components/shared/page-shell'
import { TaskActivityFilters } from '@/pages/activity/filters'
import {
  sessionRows,
  type Filters,
  type StatusFilter,
} from '@/lib/session-rows'
import { HistoryFeedback } from '@/components/task-history-feedback'
import { TaskCancelButton } from '@/components/task-cancel-button'
import { HistoryPagination, TaskListRow } from './history'
import { TaskSessionDetail } from '@/pages/activity/session-detail'
import { Button } from '@/ui/components/button'
import { ScrollArea } from '@/ui/components/scroll-area'
import { isTaskActive } from '@/lib/task-labels'
import type { DashboardAlert } from '@/lib/dashboard-alerts'
import { useTaskQuery } from '@/lib/use-task-query'
import { cn } from '@/lib/utils'

const emptyFilters: Filters = {
  cli_id: null,
  agent_id: undefined,
  cwd: null,
  query: null,
}
const pageSize = 20
const groupHeadingClass =
  'sticky top-0 z-10 bg-background px-4 pt-3 pb-1.5 text-xs font-medium text-muted-foreground'
type Selection = {
  sessionId: string
  kind?: TaskKind
  taskId?: string
  navigationKey?: number
  alert?: DashboardAlert
  from?: Selection
}
export type ActivityPageHandle = { focusSearch: () => void }

function DelegationPath() {
  return (
    <span
      className="delegation-path mb-2 flex items-center gap-3"
      aria-hidden="true"
    >
      <Monitor className="size-7" strokeWidth={1.5} />
      <span className="path-link" />
      <img
        src="/favicon.svg"
        className="size-9 shrink-0"
        alt=""
        draggable={false}
      />
      <span className="path-link" />
      <Terminal className="size-7" strokeWidth={1.5} />
    </span>
  )
}

export function ActivityPage({
  ref,
  tasks,
  agents,
  taskError,
  retryTasks,
  refreshKey,
  offline,
  cancelling,
  onCancel,
  onConfigure,
  accountAuthForCli,
  onOpenCliAccount,
  openTask,
  onOpenTaskHandled,
  feedback,
  refreshAction,
}: {
  ref?: Ref<ActivityPageHandle>
  tasks: TaskRecord[] | null
  agents: AgentConfig[]
  taskError: string
  retryTasks: () => void
  refreshKey: number
  offline: boolean
  cancelling: string | null
  onCancel: (task: TaskRecord) => Promise<void>
  onConfigure: () => void
  accountAuthForCli: (id: CliId) => CliAccountAuth | null
  onOpenCliAccount: (id: CliId) => void
  openTask: (Selection & { key: number }) | null
  onOpenTaskHandled: (key: number) => void
  feedback: ReactNode
  refreshAction: ReactNode
}) {
  const { t } = useI18n()
  const [filters, setFilters] = useState<Filters>(emptyFilters)
  const [query, setQuery] = useState('')
  const [composing, setComposing] = useState(false)
  const [directoryOpen, setDirectoryOpen] = useState(false)
  const [status, setStatus] = useState<StatusFilter>('all')
  const [kind, setKind] = useState<TaskKind>('standard')
  const [page, setPage] = useState(1)
  const [selection, setSelection] = useState<Selection | null>(null)
  const [navigationSession, setNavigationSession] =
    useState<SessionSummary | null>(null)
  const [showDetail, setShowDetail] = useState(false)
  const [workspace, setWorkspace] = useState(
    () => window.matchMedia('(width >= 53.75rem)').matches,
  )
  const selectedRow = useRef<HTMLButtonElement | null>(null)
  const listHeading = useRef<HTMLHeadingElement | null>(null)
  const listScroll = useRef<HTMLDivElement | null>(null)
  const search = useRef<HTMLInputElement>(null)
  const searchFrame = useRef<number | null>(null)

  useEffect(() => {
    const media = window.matchMedia('(width >= 53.75rem)')
    const update = () => setWorkspace(media.matches)
    update()
    media.addEventListener('change', update)
    return () => media.removeEventListener('change', update)
  }, [])

  useImperativeHandle(
    ref,
    () => ({
      focusSearch: () => {
        setShowDetail(false)
        setDirectoryOpen(false)
        if (searchFrame.current !== null)
          cancelAnimationFrame(searchFrame.current)
        searchFrame.current = requestAnimationFrame(() => {
          search.current?.focus()
          search.current?.select()
          searchFrame.current = null
        })
      },
    }),
    [],
  )

  useEffect(
    () => () => {
      if (searchFrame.current !== null)
        cancelAnimationFrame(searchFrame.current)
    },
    [],
  )
  const load = useCallback(
    () =>
      api.sessions({ ...filters, cursor: null, page, limit: pageSize }, kind),
    [filters, page, kind],
  )
  const {
    value: history,
    error,
    loading,
    retry,
  } = useTaskQuery(load, refreshKey, { kind })
  const total = history?.total ?? null
  const totalPages =
    total !== null ? Math.max(1, Math.ceil(total / pageSize)) : null
  const hasNext =
    totalPages !== null ? page < totalPages : !!history?.next_cursor

  useEffect(() => {
    if (totalPages !== null && page > totalPages) setPage(totalPages)
  }, [page, totalPages])

  const scopedTasks =
    tasks?.filter((task) => (task.kind ?? 'standard') === kind) ?? []
  const activeTurns = scopedTasks
    .filter((task) => task.parent_task_id && isTaskActive(task.state))
    .map((task) => `${task.session_id}:${task.id}`)
    .sort()
    .join(',')
  const loadActiveSessions = useCallback(async () => {
    const ids = activeTurns.split(',').filter(Boolean)
    const results = await Promise.allSettled(
      ids.map((entry) =>
        api.session(
          {
            session_id: entry.split(':')[0],
            cursor: null,
            limit: 1,
          },
          kind,
        ),
      ),
    )
    return results.flatMap((result) =>
      result.status === 'fulfilled' ? [result.value] : [],
    )
  }, [activeTurns, kind])
  const activeDetails = useTaskQuery(loadActiveSessions, refreshKey, 'manual')
  const [historicalAgentNames, setHistoricalAgentNames] = useState(
    () => new Map<string, string>(),
  )
  useEffect(() => {
    const records = [
      ...(tasks ?? []),
      ...(history?.sessions ?? []),
      ...(activeDetails.value ?? []).map(({ session }) => session),
      ...(navigationSession ? [navigationSession] : []),
    ]
    setHistoricalAgentNames((previous) => {
      const next = new Map(previous)
      for (const { agent_id, agent_name } of records) {
        if (agent_id && agent_name && !next.has(agent_id))
          next.set(agent_id, agent_name)
      }
      return next.size === previous.size ? previous : next
    })
  }, [tasks, history, activeDetails.value, navigationSession])
  const agentOptions = new Map(agents.map(({ id, name }) => [id, name]))
  for (const [id, name] of historicalAgentNames) {
    if (!agentOptions.has(id)) agentOptions.set(id, name)
  }
  const { activeRows, historyRows, hasFilters, summaryFor } = sessionRows(
    scopedTasks,
    history?.sessions ?? [],
    activeDetails.value ?? [],
    filters,
    navigationSession,
  )
  const showActive = !tasks || !!taskError || activeRows.length > 0
  const showHistory =
    status === 'all' &&
    (!history || !!error || historyRows.length > 0 || hasNext || page > 1)
  const queryValue = query.trim() || null
  const hasReset = hasFilters || !!query || status !== 'all'
  const defaultSessionId =
    activeRows[0]?.session_id ??
    (status === 'all' && (tasks || taskError) ? historyRows[0]?.id : undefined)
  const defaultTaskId = activeRows[0]?.id
  const empty =
    tasks &&
    !taskError &&
    !(filters.query && activeTurns && activeDetails.loading) &&
    !activeRows.length &&
    (status === 'active' ||
      (history && !error && !historyRows.length && !hasNext && page <= 1)) &&
    !openTask &&
    !selection?.navigationKey
  const current: Selection | null =
    selection ??
    (defaultSessionId
      ? {
          sessionId: defaultSessionId,
          taskId: defaultTaskId,
        }
      : null)

  useEffect(() => {
    if (!selection && !openTask && defaultSessionId)
      setSelection({ sessionId: defaultSessionId, taskId: defaultTaskId })
  }, [selection, openTask, defaultSessionId, defaultTaskId])

  const clearSelection = useCallback(() => {
    setSelection(null)
    setNavigationSession(null)
    setShowDetail(false)
  }, [])

  const goToPage = (next: number) => {
    clearSelection()
    setPage(next)
  }

  const applyFilters = useCallback(
    (patch: Partial<Filters>) => {
      setFilters((current) => ({ ...current, ...patch }))
      setPage(1)
      clearSelection()
    },
    [clearSelection],
  )

  useEffect(() => {
    if (composing || queryValue === filters.query || openTask) return
    const timer = window.setTimeout(
      () => applyFilters({ query: queryValue }),
      250,
    )
    return () => window.clearTimeout(timer)
  }, [composing, queryValue, filters.query, openTask, applyFilters])

  useEffect(() => {
    if (!openTask) return
    setQuery('')
    setFilters(emptyFilters)
    setPage(1)
    setStatus('all')
    setKind(openTask.kind ?? 'standard')
    setDirectoryOpen(false)
    setNavigationSession(null)
    selectedRow.current = null
    setSelection({
      sessionId: openTask.sessionId,
      taskId: openTask.taskId,
      kind: openTask.kind,
      navigationKey: openTask.key,
      alert: openTask.alert,
    })
    setShowDetail(true)
    onOpenTaskHandled(openTask.key)
  }, [openTask, onOpenTaskHandled])

  useEffect(() => {
    if (listScroll.current) listScroll.current.scrollTop = 0
  }, [filters, page, status, kind])

  const back = () => {
    setShowDetail(false)
    requestAnimationFrame(() => {
      const button = selectedRow.current?.isConnected
        ? selectedRow.current
        : listScroll.current?.querySelector<HTMLButtonElement>(
            '[aria-current=true]',
          )
      const target = button ?? listHeading.current
      target?.focus()
    })
  }

  const reset = () => {
    setStatus('all')
    setQuery('')
    applyFilters(emptyFilters)
  }
  const changeKind = (next: TaskKind) => {
    if (next === kind) return
    setKind(next)
    setDirectoryOpen(false)
    reset()
  }

  const select = (next: Selection, button: HTMLButtonElement) => {
    selectedRow.current = button
    if (next.sessionId !== navigationSession?.id) setNavigationSession(null)
    setSelection(next)
    setShowDetail(true)
  }

  const navigate = (next: Selection) => {
    changeKind(next.kind ?? 'standard')
    setNavigationSession(null)
    setSelection({ ...next, navigationKey: Date.now() })
    setShowDetail(true)
  }

  const previous = current?.from
  const showRow = (row: SessionSummary | TaskRecord) => {
    const task = 'session_id' in row ? row : undefined
    const session = 'session_id' in row ? summaryFor(row) : row
    const id = task?.session_id ?? row.id
    return (
      <li key={id}>
        <TaskListRow
          cli={row.cli_id}
          agentName={row.agent_name}
          handoff={row.handoff}
          title={'prompt' in row ? (session?.title ?? row.prompt) : row.title}
          state={row.state}
          cwd={row.cwd}
          updatedAt={row.updated_at}
          task={task}
          metadata={
            session && session.task_count > 1
              ? t('history.turnCount', { count: session.task_count })
              : undefined
          }
          selected={id === current?.sessionId}
          onOpen={(button) =>
            select({ sessionId: id, taskId: task?.id }, button)
          }
          action={
            task && (
              <TaskCancelButton
                task={task}
                offline={offline}
                cancelling={cancelling}
                onCancel={onCancel}
                compact
              />
            )
          }
        />
      </li>
    )
  }

  const filterControls = (
    <TaskActivityFilters
      searchRef={search}
      kind={kind}
      onKindChange={changeKind}
      agentOptions={agentOptions}
      filters={filters}
      query={query}
      setQuery={setQuery}
      setComposing={setComposing}
      status={status}
      setStatus={(next) => {
        setStatus(next)
        clearSelection()
      }}
      activeCount={activeRows.length}
      directoryOpen={directoryOpen}
      setDirectoryOpen={setDirectoryOpen}
      applyFilters={applyFilters}
      showDetail={showDetail && !empty}
      reset={reset}
    />
  )

  return (
    <PageShell variant="workspace" data-window-workspace="">
      <PageHeader
        title={t('nav.taskHistory')}
        left={
          !workspace &&
          showDetail &&
          !empty && (
            <Button
              type="button"
              preset="ghost"
              size="icon-sm"
              data-tauri-drag-region="false"
              onClick={back}
              title={t('session.backToList')}
              aria-label={t('session.backToList')}
            >
              <ArrowLeft />
            </Button>
          )
        }
        actions={refreshAction}
        className="gap-x-4 px-4 lg:px-5"
      >
        {filterControls}
      </PageHeader>
      {feedback && (
        <div className="max-h-1/3 shrink-0 space-y-2 overflow-y-auto border-b border-border px-4 py-2">
          {feedback}
        </div>
      )}
      {empty ? (
        <ScrollArea
          className="min-h-0 flex-1"
          viewportClassName="grid grid-cols-1 items-center pb-14"
        >
          <EmptyState
            className="mx-auto max-w-md border-0"
            preset="panel"
            title={
              hasFilters
                ? t('history.noMatches')
                : status === 'active'
                  ? t('history.noActiveTasks')
                  : kind === 'context_summary'
                    ? t('history.noSystemTasks')
                    : t('history.empty')
            }
            description={
              !hasReset && kind === 'standard'
                ? t('history.firstTask')
                : undefined
            }
            icon={
              !hasReset && kind === 'standard' ? (
                <DelegationPath />
              ) : hasFilters ? (
                <Search className="size-6" />
              ) : (
                <Activity className="size-6" />
              )
            }
            action={
              (hasReset || kind === 'standard') && (
                <Button
                  type="button"
                  size="sm"
                  preset={hasReset ? 'outline' : 'default'}
                  onClick={hasReset ? reset : onConfigure}
                >
                  {hasReset ? t('filters.reset') : t('history.configureClis')}
                </Button>
              )
            }
          />
        </ScrollArea>
      ) : (
        <div className="flex min-h-0 flex-1">
          <section
            aria-label={t('history.sessionList')}
            className={cn(
              'flex min-h-0 w-76 shrink-0 flex-col border-r border-border bg-background max-workspace:w-full max-workspace:border-r-0 xl:w-84',
              showDetail && 'max-workspace:hidden',
            )}
          >
            <ScrollArea
              viewportRef={listScroll}
              className="min-h-0 flex-1"
              viewportClassName="scroll-pt-10"
            >
              {showActive && (
                <div>
                  <h2
                    ref={listHeading}
                    tabIndex={-1}
                    className={groupHeadingClass}
                  >
                    {tasks
                      ? t('history.active', { count: activeRows.length })
                      : t('dashboard.activeTasks')}
                  </h2>
                  {(!tasks || taskError) && (
                    <div className="px-4 py-2">
                      <HistoryFeedback
                        loading={!taskError}
                        error={taskError}
                        label={t('dashboard.activeTasks')}
                        onRetry={retryTasks}
                      />
                    </div>
                  )}
                  {!!activeRows.length && (
                    <ul className="space-y-1 px-2 pb-2">
                      {activeRows.map(showRow)}
                    </ul>
                  )}
                </div>
              )}
              {showHistory && (
                <div>
                  <h2
                    ref={showActive ? undefined : listHeading}
                    tabIndex={-1}
                    className={groupHeadingClass}
                  >
                    {t('history.pastSessions')}
                  </h2>
                  {((loading && !history) || error) && (
                    <div className="px-4 py-2">
                      <HistoryFeedback
                        loading={loading && !history}
                        error={error}
                        label={t('history.sessions')}
                        onRetry={retry}
                      />
                    </div>
                  )}
                  {!!historyRows.length && (
                    <ul className="space-y-1 px-2 pb-2">
                      {historyRows.map(showRow)}
                    </ul>
                  )}
                  {tasks && history && !historyRows.length && !error && (
                    <EmptyState title={t('history.noPastSessions')} />
                  )}
                </div>
              )}
            </ScrollArea>
            {status === 'all' &&
              (page > 1 ||
                hasNext ||
                (totalPages !== null && totalPages > 1)) && (
                <div className="flex shrink-0 justify-center border-t border-border py-2">
                  <HistoryPagination
                    page={page}
                    totalPages={totalPages}
                    total={total}
                    hasNext={hasNext}
                    loading={loading}
                    label={t('history.sessions')}
                    onFirst={() => goToPage(1)}
                    onPrevious={() => goToPage(page - 1)}
                    onNext={() => goToPage(page + 1)}
                    onLast={() => {
                      if (totalPages !== null) goToPage(totalPages)
                    }}
                  />
                </div>
              )}
          </section>
          <div
            className={cn(
              'min-h-0 min-w-0 flex-1 bg-surface',
              !showDetail && 'max-workspace:hidden',
            )}
          >
            {current && (workspace || showDetail) ? (
              <TaskSessionDetail
                key={`${current.sessionId}:${current.taskId ?? ''}:${current.navigationKey ?? ''}`}
                sessionId={current.sessionId}
                kind={current.kind ?? kind}
                initialTaskId={current.taskId}
                initialAlert={current.alert}
                focusDetail={showDetail}
                focusNavigation={current.navigationKey !== undefined}
                onOpenRelated={(task, sessionId, taskId, relatedKind) =>
                  navigate({
                    sessionId,
                    taskId,
                    kind: relatedKind ?? 'standard',
                    from: {
                      ...current,
                      kind,
                      taskId: task.id,
                      alert:
                        task.id === current.taskId ? current.alert : undefined,
                    },
                  })
                }
                onReturn={previous ? () => navigate(previous) : undefined}
                refreshKey={refreshKey}
                offline={offline}
                cancelling={cancelling}
                onCancel={onCancel}
                accountAuthForCli={accountAuthForCli}
                onOpenCliAccount={onOpenCliAccount}
                onSession={
                  current.navigationKey !== undefined
                    ? setNavigationSession
                    : undefined
                }
              />
            ) : (
              <EmptyState title={t('history.selectSession')} className="p-5" />
            )}
          </div>
        </div>
      )}
    </PageShell>
  )
}
