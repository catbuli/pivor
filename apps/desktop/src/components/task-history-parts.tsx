import { useI18n } from '@/i18n'
import { useCallback, type ReactNode } from 'react'
import {
  ArrowRight,
  ChevronLeft,
  ChevronRight,
  CircleStop,
  Folder,
  LoaderCircle,
  Terminal,
} from 'lucide-react'
import type { CliId, TaskHandoff, TaskRecord, TaskState } from '@/bindings'
import { AgentLogo } from '@/components/agent-logo'
import { StatusBadge, StatusDot } from '@/components/shared/status-badge'
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { cliNames } from '@/lib/cli-labels'
import {
  nextRelativeTaskTime,
  relativeTaskTime,
  pathName,
  taskStateName,
  taskStateTones,
  taskTime,
} from '@/lib/task-labels'
import { elapsed, hasLiveElapsed } from '@/lib/task-progress'
import { nextSecond, useNow } from '@/lib/use-now'
import { cn } from '@/lib/utils'

export const taskTextClass =
  'whitespace-pre-wrap wrap-anywhere font-mono text-xs leading-relaxed tabular-nums select-text'

export function CliDefaultBadge({ resolved }: { resolved?: string }) {
  const { t } = useI18n()
  const label = t('round.cliDefault')
  const title = resolved ? t('round.cliResolved', { actual: resolved }) : label
  return (
    <span
      className="flex h-5 w-fit max-w-full min-w-0 items-center gap-1 rounded-md bg-info-subtle px-1.5 text-xs leading-5 font-medium text-info select-text"
      title={title}
    >
      <Terminal aria-hidden="true" className="size-3 shrink-0" />
      {resolved && <span className="sr-only">{label} · </span>}
      <span className="truncate">{resolved ?? label}</span>
    </span>
  )
}

export function TaskExecutionSetting({
  requested,
  resolved,
}: {
  requested?: string | null
  resolved?: string | null
}) {
  const { t } = useI18n()
  const request = requested?.trim()
  const actual = resolved?.trim()
  if (!request) return <CliDefaultBadge resolved={actual || undefined} />
  const value = actual || request
  const differs = value !== request
  const title = differs
    ? t('round.overrideResolved', { requested: request, actual: value })
    : value
  return (
    <span
      className="block max-w-full truncate font-medium text-foreground"
      title={title}
    >
      {value}
      {differs && <span className="sr-only"> · {title}</span>}
    </span>
  )
}

function TaskListTime({
  dateTime,
  task,
  selected,
}: {
  dateTime: string
  task?: TaskRecord
  selected: boolean
}) {
  const nextRelative = useCallback(
    (now: number) => nextRelativeTaskTime(dateTime, now),
    [dateTime],
  )
  const live = task && hasLiveElapsed(task)
  const fixed = task && !live && elapsed(task, 0).label
  const now = useNow(live ? nextSecond : fixed ? null : nextRelative)
  const timing = task && elapsed(task, now)
  return (
    <time
      className={cn(
        'relative max-w-26 shrink-0 truncate text-xs tabular-nums',
        selected ? 'text-foreground' : 'text-muted-foreground',
      )}
      dateTime={dateTime}
      title={timing?.description ?? taskTime(dateTime)}
    >
      {timing?.label ?? relativeTaskTime(dateTime, now)}
    </time>
  )
}

export function TaskListRow({
  agent,
  handoff,
  title,
  state,
  cwd,
  updatedAt,
  task,
  metadata,
  action,
  selected,
  onOpen,
}: {
  agent: CliId
  handoff?: TaskHandoff
  title: string
  state: TaskState
  cwd: string
  updatedAt: string
  task?: TaskRecord
  metadata?: ReactNode
  action?: ReactNode
  selected: boolean
  onOpen: (button: HTMLButtonElement) => void
}) {
  const { t } = useI18n()
  const source =
    handoff && t('handoff.from', { agent: cliNames[handoff.source_cli_id] })
  return (
    <div
      className={cn(
        'relative grid grid-cols-[minmax(0,1fr)_auto] items-center gap-y-1 transition-interactive',
        'rounded-lg px-2.5 py-2.5',
        action && 'gap-x-2',
        selected
          ? 'bg-selected ring-1 ring-brand/15 ring-inset'
          : 'hover:bg-accent',
      )}
    >
      <button
        type="button"
        className="col-span-2 col-start-1 row-span-2 row-start-1 grid min-w-0 cursor-pointer grid-cols-subgrid grid-rows-subgrid items-center rounded-sm text-left before:absolute before:inset-0 focus-visible:-outline-offset-2"
        aria-current={selected ? 'true' : undefined}
        onClick={(event) => onOpen(event.currentTarget)}
      >
        <span className="col-span-2 row-start-1 flex min-w-0 items-start gap-2">
          <span
            className="relative inline-flex shrink-0 items-center gap-1"
            title={source}
          >
            {handoff && (
              <>
                <AgentLogo agent={handoff.source_cli_id} />
                <ArrowRight
                  className="size-3 text-muted-foreground"
                  aria-hidden="true"
                />
                <span className="sr-only">{source} </span>
              </>
            )}
            <AgentLogo agent={agent} size="sm" />
          </span>
          <span className="sr-only">{cliNames[agent]}: </span>
          <span
            className="relative line-clamp-2 min-w-0 flex-1 font-medium wrap-anywhere select-text"
            title={title}
          >
            {title}
          </span>
          <TaskListTime dateTime={updatedAt} task={task} selected={selected} />
        </span>
        <span
          className={cn(
            'col-start-1 row-start-2 flex min-h-6 min-w-0 items-center gap-2 pl-6.5 text-xs',
            selected ? 'text-foreground' : 'text-muted-foreground',
          )}
        >
          <StatusDot
            tone={taskStateTones[state]}
            className={cn(
              (state === 'failed' || state === 'interrupted') && 'text-danger',
            )}
          >
            {taskStateName(state)}
          </StatusDot>
          {metadata && <span className="shrink-0">{metadata}</span>}
          <span
            className="relative inline-flex min-w-0 items-center gap-1"
            title={cwd}
          >
            <Folder aria-hidden="true" className="size-3 shrink-0" />
            <span className="truncate select-text">{pathName(cwd) || cwd}</span>
          </span>
        </span>
      </button>
      {action && (
        <div className="relative col-start-2 row-start-2 flex">{action}</div>
      )}
    </div>
  )
}

export function TaskStatus({ state }: { state: TaskState }) {
  return (
    <StatusBadge tone={taskStateTones[state]}>
      {taskStateName(state)}
    </StatusBadge>
  )
}

export function TaskCancelButton({
  task,
  offline,
  cancelling,
  compact = false,
  onCancel,
}: {
  task: TaskRecord
  offline: boolean
  cancelling: string | null
  compact?: boolean
  onCancel: (task: TaskRecord, button: HTMLButtonElement) => void
}) {
  const { t } = useI18n()
  const progress =
    task.state === 'cancelling'
      ? t('history.cancelling')
      : cancelling === task.id
        ? t('history.requesting')
        : null
  return (
    <Button
      type="button"
      size={compact ? 'icon-xs' : 'sm'}
      variant="ghost"
      className="relative text-muted-foreground hover:bg-danger-subtle hover:text-danger aria-busy:opacity-100"
      disabled={offline || !!cancelling || task.state === 'cancelling'}
      aria-busy={!!progress}
      aria-label={
        progress ?? t('history.cancelWithPrompt', { prompt: task.prompt })
      }
      title={progress ?? t('history.cancelTask')}
      onClick={(event) => onCancel(task, event.currentTarget)}
    >
      <span
        aria-hidden="true"
        className={cn(
          'inline-flex items-center gap-1',
          progress && 'invisible',
        )}
      >
        <CircleStop className="size-4 [&_rect]:fill-current" />
        {!compact && t('common.cancel')}
      </span>
      {progress && (
        <LoaderCircle aria-hidden="true" className="absolute size-4 spin" />
      )}
    </Button>
  )
}

export function HistoryFeedback({
  loading,
  error,
  label,
  onRetry,
}: {
  loading: boolean
  error: string
  label: string
  onRetry: () => void
}) {
  const { t } = useI18n()
  if (error) {
    return (
      <Alert
        variant="destructive"
        className="flex items-start justify-between gap-2"
      >
        <div className="min-w-0 wrap-anywhere">
          <AlertTitle>{t('history.loadFailed', { label })}</AlertTitle>
          <AlertDescription>{error}</AlertDescription>
        </div>
        <Button
          type="button"
          variant="outline"
          size="xs"
          onClick={onRetry}
          disabled={loading}
        >
          {t('common.retry')}
        </Button>
      </Alert>
    )
  }

  return loading ? (
    <p className="text-xs text-muted-foreground" role="status">
      {t('history.loading', { label })}
    </p>
  ) : null
}

export function HistoryPagination({
  page,
  nextCursor,
  loading,
  label,
  onPrevious,
  onNext,
}: {
  page: number
  nextCursor: string | null
  loading: boolean
  label: string
  onPrevious: () => void
  onNext: () => void
}) {
  const { t } = useI18n()
  if (page === 0 && !nextCursor) return null
  return (
    <nav
      className="flex shrink-0 items-center gap-1 whitespace-nowrap text-xs text-muted-foreground tabular-nums"
      aria-label={t('history.pagination', { label })}
    >
      <Button
        type="button"
        variant="ghost"
        size="icon-xs"
        disabled={loading || page === 0}
        onClick={onPrevious}
        aria-label={t('history.previousPage', { label })}
        title={t('history.previousPage', { label })}
      >
        <ChevronLeft />
      </Button>
      <span>{t('history.page', { page: page + 1 })}</span>
      <Button
        type="button"
        variant="ghost"
        size="icon-xs"
        disabled={loading || !nextCursor}
        onClick={onNext}
        aria-label={t('history.nextPage', { label })}
        title={t('history.nextPage', { label })}
      >
        <ChevronRight />
      </Button>
    </nav>
  )
}
