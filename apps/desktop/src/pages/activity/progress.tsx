import { useMemo } from 'react'
import { useI18n } from '@/i18n'
import {
  Activity,
  ChevronRight,
  Circle,
  CircleAlert,
  CircleCheck,
  CircleX,
  Clock3,
  LoaderCircle,
} from 'lucide-react'
import type { TaskRecord } from '@/bindings'
import { EmptyState } from '@/ui/components/empty-state'
import { Section } from '@/components/shared/section'
import { taskTextClass } from './history'
import { isTaskActive } from '@/lib/task-labels'
import {
  commandExitCode,
  elapsed,
  hasLiveElapsed,
  isProgressEvent,
  taskTimeline,
} from '@/lib/task-progress'
import { useElapsedNow } from '@/lib/use-now'
import { ElapsedTime } from '@/components/shared/elapsed-time'
import { cn } from '@/lib/utils'

const stepStatus = {
  running: {
    label: 'progress.running',
    color: 'text-info',
    icon: LoaderCircle,
  },
  unfinished: {
    label: 'progress.unfinished',
    color: 'text-muted-foreground',
    icon: Circle,
  },
  completed: {
    label: 'taskState.succeeded',
    color: 'text-success',
    icon: CircleCheck,
  },
  failed: { label: 'taskState.failed', color: 'text-danger', icon: CircleX },
  commandExited: {
    label: 'progress.exitCode',
    color: 'text-warning',
    icon: CircleAlert,
  },
  information: {
    label: 'progress.reported',
    color: 'text-muted-foreground',
    icon: Circle,
  },
} as const

export function TaskActivityLink({
  task,
  onOpen,
}: {
  task: TaskRecord
  onOpen: () => void
}) {
  const { t } = useI18n()
  const now = useElapsedNow(hasLiveElapsed(task))
  const timing = elapsed(task, now)
  const latest = useMemo(() => {
    for (let i = task.events.length - 1; i >= 0; i--) {
      const event = task.events[i]
      if (!isProgressEvent(event, task.cli_id)) continue
      const step = event.steps?.at(-1)
      if (step) return step
    }
  }, [task.cli_id, task.events])
  return (
    <button
      type="button"
      onClick={onOpen}
      className="flex w-full min-w-0 cursor-pointer items-center gap-2 rounded-lg bg-info-subtle px-3 py-2 text-left text-xs text-info transition-interactive hover:bg-accent hover:text-foreground"
      title={t('session.progress')}
      aria-label={[t('session.progress'), latest?.title, timing.description]
        .filter(Boolean)
        .join(' · ')}
    >
      <Activity aria-hidden="true" className="size-3.5 shrink-0" />
      <span className="min-w-0 flex-1 truncate" title={latest?.title}>
        {task.state === 'queued'
          ? timing.description
          : latest?.title || t('session.progress')}
      </span>
      {task.state !== 'queued' && timing.label && (
        <span className="shrink-0 tabular-nums">{timing.description}</span>
      )}
      <ChevronRight aria-hidden="true" className="size-3.5 shrink-0" />
    </button>
  )
}

function TaskElapsed({ task }: { task: TaskRecord }) {
  return elapsed(task, useElapsedNow(hasLiveElapsed(task))).description
}

export function TaskProgress({ task }: { task: TaskRecord }) {
  const { locale, t } = useI18n()
  const { timeline, omittedCount } = useMemo(
    () => taskTimeline(task.events, task.cli_id),
    [task.cli_id, task.events, locale],
  )
  const active = isTaskActive(task.state)

  return (
    <Section
      headingLevel="h3"
      title={t('progress.title')}
      actions={
        <>
          <Clock3 className="size-3.5" aria-hidden="true" />
          <TaskElapsed task={task} />
        </>
      }
      className="space-y-1"
    >
      {task.last_activity_at && (
        <p className="pb-3 text-xs text-muted-foreground tabular-nums">
          {t('progress.lastActivity')}{' '}
          <time dateTime={task.last_activity_at}>
            {new Date(task.last_activity_at).toLocaleTimeString(locale)}
          </time>
          {active && (
            <ElapsedTime
              since={task.last_activity_at}
              format={(time) => t('progress.activityAgo', { time })}
            />
          )}
        </p>
      )}
      {omittedCount > 0 && (
        <p className="pb-2 text-xs text-muted-foreground">
          {task.cli_id === 'zcode'
            ? t('progress.earlierEventsOmitted')
            : t('progress.eventsOmitted', {
                kept: task.events.length,
                omitted: omittedCount,
              })}
        </p>
      )}
      {timeline.length ? (
        <ol>
          {timeline.map((step) => {
            const state =
              step.state === 'running' && !active ? 'unfinished' : step.state
            const exitCode = commandExitCode(step)
            const {
              color,
              label,
              icon: Icon,
            } = stepStatus[exitCode === null ? state : 'commandExited']
            return (
              <li
                key={step.key}
                className="relative before:absolute before:top-6 before:-bottom-6 before:left-4 before:w-px before:bg-border last:before:hidden"
              >
                <details className="group relative">
                  <summary className="flex cursor-pointer list-none items-center gap-3 rounded-lg px-2 py-3 transition-interactive hover:bg-accent">
                    <span className="rounded-full bg-surface ring-4 ring-surface">
                      <Icon
                        className={cn(
                          'size-4',
                          color,
                          state === 'running' && 'spin',
                        )}
                        aria-hidden="true"
                      />
                    </span>
                    <span className="min-w-0 flex-1 space-y-0.5">
                      <span className="block wrap-anywhere font-medium">
                        {step.title}
                      </span>
                      {step.detail && (
                        <span className="block text-xs wrap-anywhere text-muted-foreground">
                          {step.detail}
                        </span>
                      )}
                      <span className="block text-xs text-muted-foreground tabular-nums">
                        {step.firstTime
                          ? new Date(step.firstTime).toLocaleTimeString(locale)
                          : t('progress.noTime')}
                        {step.firstTime &&
                          step.lastTime &&
                          step.firstTime !== step.lastTime &&
                          ` → ${new Date(step.lastTime).toLocaleTimeString(locale)}`}
                        {' · '}
                        {t('progress.eventCount', {
                          count: step.events.length,
                        })}
                      </span>
                    </span>
                    <span className={cn('shrink-0 text-xs', color)}>
                      {exitCode === null
                        ? t(label)
                        : t(label, { code: exitCode })}
                    </span>
                    <ChevronRight
                      className="size-3.5 shrink-0 text-muted-foreground transition-disclosure group-open:rotate-90"
                      aria-hidden="true"
                    />
                  </summary>
                  <div className="pb-3 pl-9">
                    <pre
                      className={cn(
                        taskTextClass,
                        'rounded-lg bg-background p-4',
                      )}
                      tabIndex={0}
                      aria-label={t('progress.rawEvents')}
                    >
                      {step.events
                        .map((event) => `[${event.kind}] ${event.text}`)
                        .join('\n')}
                    </pre>
                  </div>
                </details>
              </li>
            )
          })}
        </ol>
      ) : (
        <EmptyState
          className="px-0"
          title={active ? t('progress.waiting') : t('progress.empty')}
        />
      )}
    </Section>
  )
}
