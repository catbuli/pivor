import { useI18n } from '@/i18n'
import { useCallback, type ReactNode } from 'react'
import {
  ArrowRight,
  ChevronLeft,
  ChevronRight,
  ChevronsLeft,
  ChevronsRight,
  Clock,
  Folder,
  Terminal,
} from 'lucide-react'
import type { CliId, TaskHandoff, TaskRecord, TaskState } from '@/bindings'
import { CliLogo } from '@/components/cli-logo'
import { StatusBadge, StatusDot } from '@/ui/components/status-badge'
import { statusStyles } from '@/ui/presenters/status-badge'
import { Button } from '@/ui/components/button'
import {
  nextRelativeTaskTime,
  relativeTaskTime,
  pathName,
  taskIdentityLabel,
  taskStateName,
  taskProgressLabel,
  taskStateTones,
  taskTime,
} from '@/lib/task-labels'
import { elapsed, hasLiveElapsed } from '@/lib/task-progress'
import { nextSecond, useNow } from '@/lib/use-now'
import { cn } from '@/lib/utils'

export const taskTextClass =
  'whitespace-pre-wrap wrap-anywhere font-mono text-xs leading-relaxed tabular-nums select-text'

function CliDefaultBadge({ resolved }: { resolved?: string }) {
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
  cli,
  agentName,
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
  cli: CliId
  agentName?: string | null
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
  const identity = taskIdentityLabel(cli, agentName)
  const source =
    handoff &&
    t('handoff.from', {
      cli: taskIdentityLabel(handoff.source_cli_id, handoff.source_agent_name),
    })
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
                <CliLogo cli={handoff.source_cli_id} />
                <ArrowRight
                  className="size-3 text-muted-foreground"
                  aria-hidden="true"
                />
                <span className="sr-only">{source} </span>
              </>
            )}
            <CliLogo cli={cli} size="sm" />
          </span>
          <span className="sr-only">{identity}: </span>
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
            {task ? taskProgressLabel(task) : taskStateName(state)}
          </StatusDot>
          {agentName && (
            <span className="max-w-28 shrink-0 truncate font-medium text-foreground">
              {agentName}
            </span>
          )}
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

export function TaskStatus({
  state,
  label,
}: {
  state: TaskState
  label?: string
}) {
  return (
    <StatusBadge
      tone={taskStateTones[state]}
      icon={
        state === 'queued' ? (
          <Clock aria-hidden="true" className={statusStyles.icon} />
        ) : undefined
      }
    >
      {label ?? taskStateName(state)}
    </StatusBadge>
  )
}

export function HistoryPagination({
  page,
  totalPages,
  total,
  hasNext,
  loading,
  label,
  onFirst,
  onPrevious,
  onNext,
  onLast,
}: {
  page: number
  totalPages: number | null
  total: number | null
  hasNext: boolean
  loading: boolean
  label: string
  onFirst: () => void
  onPrevious: () => void
  onNext: () => void
  onLast: () => void
}) {
  const { t } = useI18n()
  if (page <= 1 && !hasNext && (totalPages === null || totalPages <= 1))
    return null
  return (
    <nav
      className="flex shrink-0 items-center gap-1 whitespace-nowrap text-xs text-muted-foreground tabular-nums"
      aria-label={t('history.pagination', { label })}
    >
      <Button
        type="button"
        preset="ghost"
        size="icon-xs"
        disabled={loading || page <= 1}
        onClick={onFirst}
        aria-label={t('history.firstPage', { label })}
        title={t('history.firstPage', { label })}
      >
        <ChevronsLeft />
      </Button>
      <Button
        type="button"
        preset="ghost"
        size="icon-xs"
        disabled={loading || page <= 1}
        onClick={onPrevious}
        aria-label={t('history.previousPage', { label })}
        title={t('history.previousPage', { label })}
      >
        <ChevronLeft />
      </Button>
      <span
        className="px-1"
        title={
          totalPages !== null && total !== null
            ? t('history.totalCount', { count: total })
            : undefined
        }
      >
        {totalPages !== null
          ? t('history.pageOf', { page, totalPages })
          : t('history.page', { page })}
      </span>
      <Button
        type="button"
        preset="ghost"
        size="icon-xs"
        disabled={loading || !hasNext}
        onClick={onNext}
        aria-label={t('history.nextPage', { label })}
        title={t('history.nextPage', { label })}
      >
        <ChevronRight />
      </Button>
      <Button
        type="button"
        preset="ghost"
        size="icon-xs"
        disabled={loading || totalPages === null || page >= totalPages}
        onClick={onLast}
        aria-label={t('history.lastPage', { label })}
        title={t('history.lastPage', { label })}
      >
        <ChevronsRight />
      </Button>
    </nav>
  )
}
