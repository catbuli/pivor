import { useRef, useState, type RefObject } from 'react'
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
import { AgentLogo } from '@/components/agent-logo'
import { ConfirmDialog } from '@/components/shared/confirm-dialog'
import { Section } from '@/components/shared/section'
import { StatusDot } from '@/components/shared/status-badge'
import { SurfaceCard } from '@/components/shared/surface-card'
import {
  HistoryFeedback,
  TaskCancelButton,
} from '@/components/task-history-parts'
import { Button } from '@/components/ui/button'
import { useI18n } from '@/i18n'
import { cliNames } from '@/lib/cli-labels'
import {
  dashboardAlerts,
  dismissAlert,
  readDismissedAlerts,
  type TaskTarget,
} from '@/lib/dashboard-alerts'
import {
  pathName,
  relativeTaskTime,
  taskStateName,
  taskStateTones,
  taskTime,
} from '@/lib/task-labels'
import { elapsed } from '@/lib/task-progress'
import { useTaskQuery } from '@/lib/use-task-query'

const rowClass =
  'flex items-center gap-2 pr-3 transition-interactive hover:bg-accent'
const openClass =
  'flex min-w-0 flex-1 cursor-pointer items-center gap-3 py-2.5 pl-4 text-left @max-2xl:py-2'
const countClass = 'text-xs font-normal text-muted-foreground tabular-nums'

function AlertSummary({
  task,
  now,
}: {
  task: TaskActivitySummary
  now: number
}) {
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
            {cliNames[task.cli_id]} · {task.prompt_preview}
          </span>
          <time
            className="shrink-0"
            dateTime={task.updated_at}
            title={taskTime(task.updated_at)}
          >
            · {relativeTaskTime(task.updated_at, now)}
          </time>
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

function ActiveSummary({ task, now }: { task: TaskRecord; now: number }) {
  const { t } = useI18n()
  const queued = task.state === 'queued'
  const timing = elapsed(task, now)
  const tone = taskStateTones[task.state]
  return (
    <>
      <AgentLogo agent={task.cli_id} size="md" />
      <span className="min-w-0 flex-1 space-y-1">
        <span className="block truncate font-semibold" title={task.prompt}>
          {task.prompt}
        </span>
        <span
          className="flex items-center gap-1 text-xs text-muted-foreground"
          title={task.cwd}
        >
          <span className="truncate">{cliNames[task.cli_id]}</span> ·
          <Folder className="size-3 shrink-0" aria-hidden="true" />
          <span className="truncate">{pathName(task.cwd)}</span>
        </span>
      </span>
      <span className="flex shrink-0 flex-col items-end gap-1 text-xs">
        <StatusDot
          tone={tone}
          className={tone === 'warning' ? 'text-warning' : 'text-info'}
        >
          {queued && task.queue_position
            ? t('dashboard.queuePosition', { position: task.queue_position })
            : taskStateName(task.state)}
        </StatusDot>
        {timing.label && (
          <span className="text-muted-foreground tabular-nums">
            {queued
              ? t('progress.queueWaiting', { time: timing.label })
              : timing.description}
          </span>
        )}
      </span>
    </>
  )
}

export function DashboardTasks({
  agentsHeading,
  activeTasks,
  loading,
  taskError,
  retryTasks,
  now,
  refreshKey,
  offline,
  cancelling,
  onActivity,
  onCancel,
}: {
  agentsHeading: RefObject<HTMLHeadingElement | null>
  activeTasks: TaskRecord[]
  loading: boolean
  taskError: string
  retryTasks: () => void
  now: number
  refreshKey: number
  offline: boolean
  cancelling: string | null
  onActivity: (task?: TaskTarget) => void
  onCancel: (task: TaskRecord) => Promise<void>
}) {
  const { t } = useI18n()
  const status = useTaskQuery(api.serviceStatus, refreshKey, 'state')
  const [dismissed, setDismissed] = useState(readDismissedAlerts)
  const [cancelId, setCancelId] = useState<string | null>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const historyButton = useRef<HTMLButtonElement>(null)
  const focusNextSection = () => {
    const target = historyButton.current ?? agentsHeading.current
    target?.focus({ preventScroll: true })
  }
  const alerts = dashboardAlerts(
    status.value?.recent_tasks ?? [],
    activeTasks,
    dismissed,
    now,
  )
  const waiting = activeTasks.filter((task) => task.state === 'waiting_input')
  const running = activeTasks.filter((task) => task.state !== 'waiting_input')
  const attentionCount = alerts.length + waiting.length
  const pending = activeTasks.find((task) => task.id === cancelId)
  const historyLink = (
    <Button
      ref={historyButton}
      type="button"
      size="xs"
      variant="ghost"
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
            {waiting.map((task) => (
              <div key={task.id} className={rowClass}>
                <button
                  type="button"
                  className={openClass}
                  onClick={() => onActivity(task)}
                >
                  <ActiveSummary task={task} now={now} />
                </button>
                <TaskCancelButton
                  task={task}
                  offline={offline}
                  cancelling={cancelling}
                  onCancel={(record, button) => {
                    trigger.current = button
                    setCancelId(record.id)
                  }}
                  compact
                />
              </div>
            ))}
            {alerts.slice(0, 2).map((task) => (
              <div key={task.id} className={rowClass}>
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
                  <AlertSummary task={task} now={now} />
                </button>
                <Button
                  type="button"
                  variant="ghost"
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
            {running.map((task) => (
              <div key={task.id} className={rowClass}>
                <button
                  type="button"
                  className={openClass}
                  onClick={() => onActivity(task)}
                >
                  <ActiveSummary task={task} now={now} />
                </button>
                <TaskCancelButton
                  task={task}
                  offline={offline}
                  cancelling={cancelling}
                  onCancel={(record, button) => {
                    trigger.current = button
                    setCancelId(record.id)
                  }}
                  compact
                />
              </div>
            ))}
          </SurfaceCard>
        </Section>
      )}
      <ConfirmDialog
        open={!!pending}
        title={t('dashboard.cancelTitle')}
        description={
          pending && (
            <span className="line-clamp-4 wrap-anywhere">
              {cliNames[pending.cli_id]} · {pending.prompt}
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
