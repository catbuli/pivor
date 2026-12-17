import {
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
  type RefObject,
} from 'react'
import {
  Activity,
  ArrowUpRight,
  ChevronRight,
  CircleAlert,
  CircleX,
  Folder,
  TriangleAlert,
  X,
} from 'lucide-react'
import { api } from '@/api'
import type { TaskActivitySummary, TaskRecord } from '@/bindings'
import { CliLogo } from '@/components/cli-logo'
import { ConfirmDialog } from '@/components/shared/confirm-dialog'
import { Section } from '@/components/shared/section'
import { StatusDot } from '@/ui/components/status-badge'
import { SurfaceCard } from '@/ui/components/surface-card'
import { HistoryFeedback } from '@/components/task-history-feedback'
import { TaskCancelButton } from '@/components/task-cancel-button'
import { Button } from '@/ui/components/button'
import { useI18n } from '@/i18n'
import {
  dashboardAlerts,
  dismissAlert,
  failureWindow,
  readDismissedAlerts,
  type TaskTarget,
} from '@/lib/dashboard-alerts'
import {
  nextRelativeTaskTime,
  pathName,
  relativeTaskTime,
  taskIdentityLabel,
  taskProgressLabel,
  taskStateTones,
  taskTime,
} from '@/lib/task-labels'
import { elapsed, hasLiveElapsed } from '@/lib/task-progress'
import { useElapsedNow, useNow } from '@/lib/use-now'
import { useTaskQuery } from '@/lib/use-task-query'
import { cn } from '@/lib/utils'

const rowClass = 'flex items-center gap-2 pr-3 transition-interactive'
const openClass =
  'flex min-w-0 flex-1 cursor-pointer items-center gap-3 py-2.5 pl-4 text-left @max-2xl:py-2'
const countClass = 'text-xs font-normal text-muted-foreground tabular-nums'

function AlertSummary({ task }: { task: TaskActivitySummary }) {
  const { t } = useI18n()
  const category = task.failure_category
  const reason =
    category && category !== 'unknown' ? t(`failure.${category}`) : null
  const title = task.stop_unconfirmed
    ? t('dashboard.stopUnconfirmed')
    : [t('dashboard.failed'), reason].filter(Boolean).join(' · ')
  return (
    <>
      {task.stop_unconfirmed ? (
        <TriangleAlert
          className="size-4 shrink-0 text-warning"
          aria-hidden="true"
        />
      ) : (
        <CircleX className="size-4 shrink-0 text-danger" aria-hidden="true" />
      )}
      <span className="min-w-0 flex-1 space-y-1">
        <span className="block font-semibold">{title}</span>
        <span className="flex items-center gap-1 text-xs text-muted-foreground">
          <span className="truncate" title={task.prompt_preview}>
            {taskIdentityLabel(task.cli_id, task.agent_name)} ·{' '}
            {task.prompt_preview}
          </span>
          <AlertTime dateTime={task.updated_at} />
        </span>
      </span>
      <span className="flex shrink-0 items-center gap-1 text-xs font-medium">
        <span className="@max-md:sr-only">
          {t(
            task.stop_unconfirmed
              ? 'dashboard.viewDetails'
              : 'dashboard.viewReason',
          )}
        </span>
        <ChevronRight className="size-3.5" aria-hidden="true" />
      </span>
    </>
  )
}

function AlertTime({ dateTime }: { dateTime: string }) {
  const nextTick = useCallback(
    (now: number) => nextRelativeTaskTime(dateTime, now),
    [dateTime],
  )
  const now = useNow(nextTick)
  return (
    <time className="shrink-0" dateTime={dateTime} title={taskTime(dateTime)}>
      · {relativeTaskTime(dateTime, now)}
    </time>
  )
}

function ActiveTime({ task }: { task: TaskRecord }) {
  const { t } = useI18n()
  const timing = elapsed(task, useElapsedNow(hasLiveElapsed(task)))
  const label = !timing.label
    ? undefined
    : task.state === 'queued'
      ? t('progress.queueWaiting', { time: timing.label })
      : timing.description
  return (
    <span
      className="col-start-3 row-start-2 truncate text-right text-xs text-muted-foreground tabular-nums @2xl:col-start-5 @2xl:row-start-1"
      title={label}
    >
      {label}
    </span>
  )
}

function ActiveTaskRow({
  task,
  newTask,
  newApproval,
  offline,
  cancelling,
  onActivity,
  onCancel,
}: {
  task: TaskRecord
  newTask: boolean
  newApproval: boolean
  offline: boolean
  cancelling: string | null
  onActivity: (task?: TaskTarget) => void
  onCancel: (task: TaskRecord, button: HTMLButtonElement) => void
}) {
  const { t } = useI18n()
  const [enter] = useState(newTask)
  const [attention] = useState(newApproval)
  const waiting = task.state === 'waiting_input'
  const tone = taskStateTones[task.state]
  const identity = taskIdentityLabel(task.cli_id, task.agent_name)
  const status =
    task.state === 'queued' &&
    task.queue_position &&
    task.queue_wait_reason !== 'context_summary' &&
    task.handoff?.summary_status !== 'pending'
      ? t('dashboard.queuePosition', { position: task.queue_position })
      : taskProgressLabel(task)

  return (
    <div
      className={cn(
        rowClass,
        waiting
          ? 'relative isolate bg-warning-subtle hover:bg-warning-subtle/75'
          : 'hover:bg-accent',
        enter && 'animate-row-enter',
      )}
    >
      {waiting && attention && (
        <span
          className="pointer-events-none absolute inset-0 -z-10 animate-attention-once"
          aria-hidden="true"
        />
      )}
      <button
        type="button"
        className="grid min-w-0 flex-1 cursor-pointer grid-cols-[1.75rem_minmax(0,2fr)_minmax(0,1fr)] items-center gap-x-2.5 gap-y-1 py-2.5 pl-4 text-left @max-2xl:py-2 @2xl:grid-cols-[1.75rem_minmax(0,2fr)_minmax(0,1fr)_minmax(0,1fr)_8.5rem_8rem]"
        onClick={() => onActivity(task)}
      >
        <span className="row-span-2 @2xl:row-span-1">
          <CliLogo cli={task.cli_id} size="md" />
        </span>
        <span className="truncate font-semibold" title={task.prompt}>
          {task.prompt}
        </span>
        <span className="col-start-2 row-start-2 flex min-w-0 items-center gap-1.5 @2xl:contents">
          <span
            className="truncate text-xs text-muted-foreground"
            title={identity}
          >
            {identity}
          </span>
          <span
            className="flex min-w-0 items-center gap-1 text-xs text-muted-foreground"
            title={task.cwd}
          >
            <Folder className="size-3 shrink-0" aria-hidden="true" />
            <span className="truncate">{pathName(task.cwd)}</span>
          </span>
        </span>
        <ActiveTime task={task} />
        <span
          className={cn(
            'col-start-3 row-start-1 flex min-w-0 items-center justify-end gap-1.5 text-xs tabular-nums @2xl:col-start-6',
            tone === 'warning' ? 'text-warning' : 'text-info',
          )}
        >
          {waiting ? (
            <TriangleAlert
              className="size-3.5 shrink-0"
              aria-hidden="true"
            />
          ) : (
            <StatusDot tone={tone} />
          )}
          <span className="truncate" title={status}>
            {status}
          </span>
        </span>
      </button>
      <TaskCancelButton
        task={task}
        offline={offline}
        cancelling={cancelling}
        onCancel={onCancel}
        compact
      />
    </div>
  )
}

export function DashboardTasks({
  clisHeading,
  activeTasks,
  loading,
  taskError,
  retryTasks,
  refreshKey,
  offline,
  cancelling,
  onActivity,
  onCancel,
}: {
  clisHeading: RefObject<HTMLHeadingElement | null>
  activeTasks: TaskRecord[]
  loading: boolean
  taskError: string
  retryTasks: () => void
  refreshKey: number
  offline: boolean
  cancelling: string | null
  onActivity: (task?: TaskTarget) => void
  onCancel: (task: TaskRecord) => Promise<void>
}) {
  const { t } = useI18n()
  const status = useTaskQuery(api.serviceStatus, refreshKey, 'state')
  const [dismissed, setDismissed] = useState(readDismissedAlerts)
  const recent = status.value?.recent_tasks
  const nextExpiry = useCallback(
    (now: number) => {
      let next = Infinity
      for (const task of recent ?? []) {
        if (
          task.state !== 'failed' ||
          task.stop_unconfirmed ||
          dismissed.includes(task.id)
        )
          continue
        const expiry = Date.parse(task.updated_at) + failureWindow
        if (expiry > now) next = Math.min(next, expiry)
      }
      return next
    },
    [recent, dismissed],
  )
  const now = useNow(recent?.length ? nextExpiry : null)
  const [cancelId, setCancelId] = useState<string | null>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const historyButton = useRef<HTMLButtonElement>(null)
  const seenTasks = useRef<Set<string> | null>(null)
  const seenApprovals = useRef(new Set<string>())
  useLayoutEffect(() => {
    if (loading) return
    const displayed = (seenTasks.current ??= new Set<string>())
    for (const task of activeTasks) {
      displayed.add(task.id)
      if (task.state === 'waiting_input') seenApprovals.current.add(task.id)
    }
  }, [activeTasks, loading])
  const focusNextSection = () => {
    const target = historyButton.current ?? clisHeading.current
    target?.focus({ preventScroll: true })
  }
  const alerts = dashboardAlerts(recent ?? [], activeTasks, dismissed, now)
  const waiting = activeTasks.filter((task) => task.state === 'waiting_input')
  const running = activeTasks.filter((task) => task.state !== 'waiting_input')
  const attentionCount = alerts.length + waiting.length
  const pending = activeTasks.find((task) => task.id === cancelId)
  const renderActiveTask = (task: TaskRecord) => (
    <ActiveTaskRow
      key={task.id}
      task={task}
      newTask={!!seenTasks.current && !seenTasks.current.has(task.id)}
      newApproval={
        task.state === 'waiting_input' && !seenApprovals.current.has(task.id)
      }
      offline={offline}
      cancelling={cancelling}
      onActivity={onActivity}
      onCancel={(record, button) => {
        trigger.current = button
        setCancelId(record.id)
      }}
    />
  )
  const historyLink = (
    <Button
      ref={historyButton}
      type="button"
      size="xs"
      preset="ghost"
      onClick={() => onActivity()}
    >
      {t('dashboard.historyLink')}
      <ArrowUpRight />
    </Button>
  )

  return (
    <>
      {!offline && status.error && (
        <HistoryFeedback
          loading={status.loading}
          error={status.error}
          label={t('dashboard.attention')}
          onRetry={status.retry}
        />
      )}
      {attentionCount > 0 && (
        <Section
          icon={CircleAlert}
          title={
            <>
              {t('dashboard.attention')}
              <span className={countClass}>{attentionCount}</span>
            </>
          }
          actions={historyLink}
        >
          <SurfaceCard padding="none">
            {waiting.map(renderActiveTask)}
            {alerts.slice(0, 2).map((task) => (
              <div key={task.id} className={cn(rowClass, 'hover:bg-accent')}>
                <button
                  type="button"
                  className={openClass}
                  onClick={() =>
                    onActivity({
                      id: task.id,
                      session_id: task.session_id,
                      alert: task.stop_unconfirmed ? 'stop' : 'failure',
                    })
                  }
                >
                  <AlertSummary task={task} />
                </button>
                <Button
                  type="button"
                  preset="ghost"
                  size="icon-xs"
                  className="text-muted-foreground"
                  title={t('dashboard.dismiss')}
                  aria-label={`${t('dashboard.dismiss')} · ${task.prompt_preview}`}
                  onClick={() => {
                    setDismissed(dismissAlert(task.id, dismissed))
                    requestAnimationFrame(focusNextSection)
                  }}
                >
                  <X />
                </Button>
              </div>
            ))}
          </SurfaceCard>
        </Section>
      )}
      {!offline && (loading || taskError) && (
        <HistoryFeedback
          loading={loading && !taskError}
          error={taskError}
          label={t('dashboard.activeTasks')}
          onRetry={retryTasks}
        />
      )}
      {running.length > 0 && (
        <Section
          icon={Activity}
          title={
            <>
              {t('dashboard.activeTasks')}
              <span className={countClass}>{running.length}</span>
            </>
          }
          actions={attentionCount ? undefined : historyLink}
        >
          <SurfaceCard padding="none">
            {running.map(renderActiveTask)}
          </SurfaceCard>
        </Section>
      )}
      <ConfirmDialog
        open={!!pending}
        title={t('dashboard.cancelTitle')}
        description={
          pending && (
            <span className="line-clamp-4 wrap-anywhere">
              {taskIdentityLabel(pending.cli_id, pending.agent_name)} ·{' '}
              {pending.prompt}
            </span>
          )
        }
        confirmLabel={t('dashboard.confirmCancel')}
        cancelLabel={t('dashboard.keepTask')}
        busy={!!pending && cancelling === pending.id}
        disabled={offline || !!cancelling || pending?.state === 'cancelling'}
        onClose={() => setCancelId(null)}
        onConfirm={async () => {
          if (pending) await onCancel(pending)
          setCancelId(null)
        }}
        onCloseAutoFocus={() => {
          const button = trigger.current
          if (button?.isConnected && !button.disabled) button.focus()
          else focusNextSection()
        }}
      />
    </>
  )
}
