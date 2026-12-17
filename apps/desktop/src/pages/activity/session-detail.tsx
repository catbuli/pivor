import { useI18n } from '@/i18n'
import { useCallback, useEffect, useRef, useState } from 'react'
import { ArrowLeft, ArrowUpRight, Folder } from 'lucide-react'
import { Tabs } from 'radix-ui'
import { api, errorMessage } from '@/api'
import type {
  CliAccountAuth,
  CliId,
  SessionSummary,
  TaskKind,
  TaskRecord,
} from '@/bindings'
import { CliLogo } from '@/components/cli-logo'
import { CopyButton } from '@/components/shared/copy-button'
import { SegmentedControl } from '@/ui/components/segmented-control'
import { HistoryFeedback } from '@/components/task-history-feedback'
import { TaskCancelButton } from '@/components/task-cancel-button'
import { TaskExecutionSetting, TaskStatus } from './history'
import { TaskRound, type TaskActions } from '@/pages/activity/round'
import { TaskTurnPicker } from '@/pages/activity/turn-picker'
import { Button } from '@/ui/components/button'
import { ScrollArea } from '@/ui/components/scroll-area'
import type { DashboardAlert } from '@/lib/dashboard-alerts'
import {
  agentFallbackNotice,
  approvalSandbox,
  handoffContext,
  handoffWorkspace,
  isTaskActive,
  permissionChange,
  shortPath,
  taskIdentityLabel,
  taskPermission,
  taskProgressLabel,
  summaryStatusLabel,
} from '@/lib/task-labels'
import { useTaskQuery } from '@/lib/use-task-query'
import { useToast } from '@/lib/use-toast'
import { cn } from '@/lib/utils'

const pageSize = 20
const firstPage = [null]

const tabs = [
  { id: 'overview', label: 'session.overview' },
  { id: 'progress', label: 'session.progress' },
  { id: 'metadata', label: 'session.metadata' },
] as const

function RelatedTaskButton({
  id,
  label,
  offline,
  missing,
  onOpen,
}: {
  id: string
  label: string
  offline: boolean
  missing: string
  onOpen: (task: TaskRecord) => void
}) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const open = async () => {
    setBusy(true)
    setError('')
    try {
      onOpen(await api.task(id))
    } catch (error) {
      setError(
        (error as { code?: string })?.code === 'task_not_found'
          ? missing
          : errorMessage(error),
      )
    } finally {
      setBusy(false)
    }
  }
  return (
    <>
      <Button
        type="button"
        size="xs"
        preset="link"
        className="px-0"
        title={id}
        disabled={offline || busy}
        onClick={() => void open()}
      >
        {label}
        <ArrowUpRight aria-hidden="true" />
      </Button>
      {error && <span role="status">{error}</span>}
    </>
  )
}

function HandoffSummary({
  task,
  offline,
  onOpen,
  onSkipped,
}: {
  task: TaskRecord
  offline: boolean
  onOpen: (task: TaskRecord) => void
  onSkipped: () => void
}) {
  const { t } = useI18n()
  const [requested, setRequested] = useState(false)
  const notify = useToast()
  const handoff = task.handoff
  const id = handoff?.summary_task_id
  const status = handoff?.summary_status
  if (!status) return null
  const skip = async () => {
    if (!id) return
    setRequested(true)
    try {
      await api.cancel(id)
      onSkipped()
    } catch (error) {
      setRequested(false)
      notify({ tone: 'error', message: errorMessage(error) })
    }
  }
  return (
    <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
      <span>{t('contextSummary.title')}</span>
      <span role="status">
        {summaryStatusLabel(status, handoff?.summary_reason)}
      </span>
      {id && (
        <RelatedTaskButton
          id={id}
          label={t('contextSummary.view')}
          missing={t('contextSummary.missing')}
          offline={offline}
          onOpen={onOpen}
        />
      )}
      {id && status === 'pending' && task.state === 'queued' && (
        <Button
          type="button"
          size="xs"
          preset="outline"
          disabled={offline || requested}
          onClick={() => void skip()}
        >
          {t(requested ? 'contextSummary.skipping' : 'contextSummary.skip')}
        </Button>
      )}
    </div>
  )
}

export function TaskSessionDetail({
  sessionId,
  kind,
  initialTaskId,
  initialAlert,
  refreshKey,
  offline,
  cancelling,
  onCancel,
  accountAuthForCli,
  onOpenCliAccount,
  focusDetail,
  focusNavigation,
  onSession,
  onOpenRelated,
  onReturn,
}: TaskActions & {
  sessionId: string
  kind: TaskKind
  initialTaskId?: string
  initialAlert?: DashboardAlert
  refreshKey: number
  focusDetail: boolean
  focusNavigation: boolean
  accountAuthForCli: (id: CliId) => CliAccountAuth | null
  onOpenCliAccount: (id: CliId) => void
  onSession?: (session: SessionSummary) => void
  onOpenRelated: (
    task: TaskRecord,
    sessionId: string,
    taskId?: string,
    kind?: TaskKind,
  ) => void
  onReturn?: () => void
}) {
  const { t } = useI18n()
  const [cursors, setCursors] = useState<(string | null)[] | null>(null)
  const [firstTurnOnPage, setFirstTurnOnPage] = useState(false)
  const [chosenTask, setChosenTask] = useState<string | null>(null)
  const [tab, setTab] = useState('overview')
  const [scrolled, setScrolled] = useState(false)
  const located = useRef<(string | null)[]>(firstPage)
  const pinnedTurn = useRef(false)
  const pane = useRef<HTMLDivElement>(null)
  const heading = useRef<HTMLHeadingElement>(null)
  const focused = useRef(false)
  const load = useCallback(async () => {
    let path = cursors ?? located.current
    const fetchPage = (cursor: string | null) =>
      api.session({ session_id: sessionId, cursor, limit: pageSize }, kind)
    let detail = await fetchPage(path.at(-1) ?? null)
    if (!cursors && !pinnedTurn.current) {
      while (
        detail.next_cursor &&
        !detail.tasks.some(
          ({ id }) => id === (initialTaskId ?? detail.session.latest_task_id),
        )
      ) {
        path = [...path, detail.next_cursor]
        detail = await fetchPage(detail.next_cursor)
      }
    }
    return { detail, path }
  }, [sessionId, kind, initialTaskId, cursors])
  const { value, previousValue, error, loading, retry } = useTaskQuery(
    load,
    refreshKey,
    { sessionId },
  )
  useEffect(() => {
    if (value && !cursors) located.current = value.path
  }, [value, cursors])
  const session = (value ?? previousValue)?.detail.session
  const turns = value?.detail.tasks ?? []
  const selectedId =
    chosenTask ??
    (cursors
      ? turns.at(firstTurnOnPage ? 0 : -1)?.id
      : (initialTaskId ?? session?.latest_task_id))
  const loadTask = useCallback(
    async () => (selectedId ? api.task(selectedId) : null),
    [selectedId],
  )
  const taskQuery = useTaskQuery(loadTask, refreshKey, {
    taskId: selectedId ?? '',
  })
  const task = taskQuery.value?.id === selectedId ? taskQuery.value : null
  const permissionNotice = task && permissionChange(task)
  const sandbox = task && approvalSandbox(task)
  const fallbackNotice = agentFallbackNotice(task?.agent_fallback_reason)
  const handoff = task?.handoff
  const summaryOrigin = task?.summary_origin
  const ownerId = handoff?.worktree_owner_session_id
  const readError = error || taskQuery.error
  const missingRelated =
    onReturn &&
    (readError === 'Session not found' || readError === 'Task not found')

  useEffect(() => {
    const viewport = pane.current
    if (!viewport) return
    const update = () => setScrolled(viewport.scrollTop > 0)
    update()
    viewport.addEventListener('scroll', update, { passive: true })
    return () => viewport.removeEventListener('scroll', update)
  }, [sessionId])

  useEffect(() => {
    if (session) onSession?.(session)
  }, [session, onSession])

  useEffect(() => {
    if (!focusDetail) {
      focused.current = false
      return
    }
    if (
      focused.current ||
      (!task && !error && !taskQuery.error) ||
      !heading.current
    )
      return
    if (focusNavigation || window.matchMedia('(width < 53.75rem)').matches) {
      focused.current = true
      heading.current.focus({ preventScroll: true })
    }
  }, [focusDetail, focusNavigation, task, error, taskQuery.error])

  const selectTab = useCallback((next: string) => {
    setTab(next)
    pane.current?.scrollTo({ top: 0 })
  }, [])
  const openProgress = useCallback(() => {
    selectTab('progress')
    requestAnimationFrame(() => {
      pane.current
        ?.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]')
        ?.focus({ preventScroll: true })
    })
  }, [selectTab])
  const changePage = (path: (string | null)[], first = false) => {
    setFirstTurnOnPage(first)
    setCursors(path)
    setChosenTask(null)
    pane.current?.scrollTo({ top: 0 })
  }
  const cancel = async (record: TaskRecord) => {
    await onCancel(record)
    taskQuery.retry()
  }
  const selectedTurn = turns.find((turn) => turn.id === selectedId)
  const state = task?.state ?? selectedTurn?.state ?? session?.state
  const cwd = task?.cwd ?? session?.cwd
  const title = session?.title ?? task?.prompt ?? t('session.details')
  const cli = task?.cli_id ?? session?.cli_id
  const identity =
    cli &&
    taskIdentityLabel(cli, task ? task.agent_name : selectedTurn?.agent_name)
  const path = cursors ?? value?.path ?? located.current
  const roundPage = path.length - 1
  const visibleTurns = value?.detail.tasks ?? previousValue?.detail.tasks ?? []
  const visiblePage = ((value ?? previousValue)?.path.length ?? 1) - 1

  return (
    <ScrollArea
      viewportRef={pane}
      className="h-full min-h-0"
      viewportClassName="scroll-pt-12"
      aria-label={t('session.details')}
    >
      <Tabs.Root value={tab} onValueChange={selectTab} className="@container">
        <header className="space-y-1 px-4 pt-4 pb-1">
          {onReturn && (
            <Button type="button" preset="ghost" size="xs" onClick={onReturn}>
              <ArrowLeft aria-hidden="true" />
              {t('handoff.return')}
            </Button>
          )}
          <div className="flex min-h-7 min-w-0 items-center gap-2">
            <h2
              ref={heading}
              tabIndex={-1}
              className="min-w-0 flex-1 truncate text-wordmark font-semibold tracking-tight select-text @lg:text-lg"
              title={title}
            >
              {title}
            </h2>
            {state && (
              <TaskStatus
                state={state}
                label={task ? taskProgressLabel(task) : undefined}
              />
            )}
            {task && isTaskActive(task.state) && (
              <TaskCancelButton
                task={task}
                offline={offline}
                cancelling={cancelling}
                onCancel={cancel}
              />
            )}
          </div>
          <div className="flex min-w-0 flex-col gap-1 text-xs text-muted-foreground @lg:flex-row @lg:items-center @lg:gap-3">
            <div className="flex min-h-6 min-w-0 items-center gap-2 @lg:flex-1">
              {cli && (
                <span
                  className="inline-flex max-w-1/2 shrink-0 items-center gap-1.5 font-medium text-foreground"
                  title={identity}
                >
                  <CliLogo cli={cli} />
                  <span className="truncate">{identity}</span>
                </span>
              )}
              {cwd && (
                <span className="inline-flex min-w-0 items-center gap-1.5">
                  <Folder aria-hidden="true" className="size-3.5 shrink-0" />
                  <span className="truncate select-text" dir="rtl" title={cwd}>
                    <bdi dir="ltr">{shortPath(cwd)}</bdi>
                  </span>
                  <CopyButton text={cwd} label={t('common.workingDirectory')} />
                </span>
              )}
            </div>
            <dl className="flex min-h-5 min-w-0 flex-wrap items-center gap-x-3 gap-y-1 leading-5 @lg:max-w-2/3 @xl:gap-x-4">
              {task &&
                [
                  {
                    label: t('round.model'),
                    value: (
                      <TaskExecutionSetting
                        requested={task.model}
                        resolved={task.resolved_model}
                      />
                    ),
                  },
                  {
                    label: t('session.effort'),
                    value: (
                      <TaskExecutionSetting
                        requested={task.reasoning_effort}
                        resolved={task.resolved_reasoning_effort}
                      />
                    ),
                  },
                  {
                    label: t('round.permission'),
                    value: (
                      <span
                        className="block truncate font-medium text-foreground"
                        title={taskPermission(task.permission)}
                      >
                        {taskPermission(task.permission)}
                      </span>
                    ),
                  },
                ].map(({ label, value }) => (
                  <div
                    key={label}
                    className="flex min-w-0 items-center gap-1.5 last:max-w-40 last:shrink-0"
                  >
                    <dt className="shrink-0">{label}</dt>
                    <dd className="min-w-0 select-text">{value}</dd>
                  </div>
                ))}
            </dl>
          </div>
          {fallbackNotice && (
            <p className="wrap-anywhere text-xs leading-5 text-warning select-text">
              {fallbackNotice}
            </p>
          )}
          {permissionNotice && (
            <p className="wrap-anywhere text-xs leading-5 text-warning select-text">
              {permissionNotice}
            </p>
          )}
          {sandbox && (
            <p className="wrap-anywhere text-xs leading-5 text-muted-foreground select-text">
              {sandbox.notice}
            </p>
          )}
          {task && handoff && (
            <div className="space-y-0.5 text-xs text-muted-foreground">
              <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                <Button
                  type="button"
                  size="xs"
                  preset="link"
                  className="max-w-full px-0"
                  title={handoff.source_task_id}
                  disabled={offline}
                  onClick={() =>
                    onOpenRelated(
                      task,
                      handoff.source_session_id,
                      handoff.source_task_id,
                    )
                  }
                >
                  <span className="truncate">
                    {t('handoff.from', {
                      cli: taskIdentityLabel(
                        handoff.source_cli_id,
                        handoff.source_agent_name,
                      ),
                    })}
                  </span>
                  <ArrowUpRight aria-hidden="true" />
                </Button>
                <span className="select-text">{handoffWorkspace(handoff)}</span>
              </div>
              <p className="wrap-anywhere select-text">
                {handoffContext(handoff)}
              </p>
              <HandoffSummary
                key={task.id}
                task={task}
                offline={offline}
                onOpen={(related) =>
                  onOpenRelated(
                    task,
                    related.session_id,
                    related.id,
                    related.kind,
                  )
                }
                onSkipped={taskQuery.retry}
              />
            </div>
          )}
          {task && summaryOrigin && (
            <div className="flex flex-wrap gap-x-3 text-xs text-muted-foreground">
              {[
                {
                  id: summaryOrigin.source_task_id,
                  label: t('contextSummary.sourceTask'),
                },
                {
                  id: summaryOrigin.target_task_id,
                  label: t('contextSummary.targetTask'),
                },
              ].map(({ id, label }) => (
                <RelatedTaskButton
                  key={id}
                  id={id}
                  label={label}
                  offline={offline}
                  missing={t('handoff.unavailable')}
                  onOpen={(related) =>
                    onOpenRelated(
                      task,
                      related.session_id,
                      related.id,
                      related.kind,
                    )
                  }
                />
              ))}
            </div>
          )}
        </header>
        <div
          className={cn(
            'sticky top-0 z-10 flex items-center justify-between gap-2 border-b border-border px-4 transition-interactive',
            scrolled
              ? 'bg-surface/90 shadow-navigation backdrop-blur-md'
              : 'bg-surface',
          )}
        >
          <SegmentedControl
            label={t('session.taskDetails')}
            kind="tabs"
            preset="underline"
            options={tabs.map(({ id, label }) => ({ id, label: t(label) }))}
          />
          {session && session.task_count > 1 && (
            <TaskTurnPicker
              turns={visibleTurns}
              selectedId={selectedId}
              offset={visiblePage * pageSize}
              total={session.task_count}
              disabled={!value}
              hasNext={!!value?.detail.next_cursor}
              onSelect={(id) => {
                pinnedTurn.current = true
                setChosenTask(id)
                pane.current?.scrollTo({ top: 0 })
              }}
              onPage={(direction) => {
                if (direction === 'previous') changePage(path.slice(0, -1))
                else if (value?.detail.next_cursor)
                  changePage([...path, value.detail.next_cursor], true)
              }}
            />
          )}
        </div>
        {((loading && !value) ||
          error ||
          taskQuery.error ||
          (selectedId && !task)) && (
          <div className="space-y-2 p-4">
            <HistoryFeedback
              loading={
                (loading && !value) ||
                (!!selectedId && taskQuery.loading && !task)
              }
              error={
                missingRelated
                  ? t(
                      kind === 'context_summary'
                        ? 'contextSummary.missing'
                        : 'handoff.unavailable',
                    )
                  : readError
              }
              label={t(error || !value ? 'session.label' : 'session.turnLabel')}
              onRetry={error ? retry : taskQuery.retry}
            />
            {error && roundPage > 0 && (
              <Button
                type="button"
                size="xs"
                preset="outline"
                onClick={() => changePage(firstPage)}
              >
                {t('session.firstPage')}
              </Button>
            )}
          </div>
        )}
        {task && (
          <div
            key={task.id}
            className="motion-safe:animate-[panel-enter_var(--motion-duration-snappy)_var(--motion-ease-arrive)]"
          >
            <TaskRound
              alert={task.id === initialTaskId ? initialAlert : undefined}
              task={task}
              offline={offline}
              onProgress={openProgress}
              accountAuth={accountAuthForCli(task.cli_id)}
              onOpenCliAccount={onOpenCliAccount}
              onOpenOwner={
                ownerId ? () => onOpenRelated(task, ownerId) : undefined
              }
              sessionActive={isTaskActive(session?.state ?? task.state)}
            />
          </div>
        )}
      </Tabs.Root>
    </ScrollArea>
  )
}
