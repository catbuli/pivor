import { ChevronDown, ChevronLeft, ChevronRight, ChevronUp, X } from 'lucide-react'
import { useId, useLayoutEffect, useRef } from 'react'
import type { TaskApproval, TaskRecord } from '@/bindings'
import { useI18n } from '@/i18n'
import { agentFallbackNotice, taskProgressLabel } from '@/lib/task-labels'
import { taskTimeline } from '@/lib/task-progress'
import { runEndpoints } from './inspector'
import { taskTitle } from './model'
import { formatTopologyTime, terminalState } from './motion'
import type { RunRelation, TopologyGraph } from './types'

export const relationMark: Partial<Record<RunRelation, string>> = {
  resume: '»',
  handoff: '◇',
  context_summary: '◇',
}

export function FocusTaskCard({
  graph,
  task,
  detail,
  now,
  approval,
  demo,
  index,
  count,
  collapsed,
  onPage,
  onToggle,
  onResize,
  onInspect,
  onHover,
  onApproval,
  onDismiss,
}: {
  graph: TopologyGraph
  task: TaskRecord
  detail?: TaskRecord
  now: number
  approval?: TaskApproval
  demo: boolean
  index: number
  count: number
  collapsed: boolean
  onPage: (step: -1 | 1) => void
  onToggle: () => void
  onResize: (height: number) => void
  onInspect: () => void
  onHover: (hovered: boolean) => void
  onApproval: (task: TaskRecord, approval: TaskApproval) => void
  onDismiss: (taskId: string, requestId: string) => void
}) {
  const { t } = useI18n()
  const card = useRef<HTMLElement>(null)
  const id = useId()
  useLayoutEffect(() => {
    const element = card.current
    if (!element) return
    const measure = () => onResize(element.getBoundingClientRect().height)
    const resize = new ResizeObserver(measure)
    measure()
    resize.observe(element)
    return () => resize.disconnect()
  }, [collapsed, onResize])

  const steps = taskTimeline(
    detail?.events ?? task.events ?? [],
    task.cli_id,
  ).timeline.sort((a, b) => (b.lastTime ?? '').localeCompare(a.lastTime ?? ''))
  const running = steps.find((step) => step.state === 'running')
  const completed = steps.find((step) => step.state === 'completed')
  const step =
    task.state === 'running' && running
      ? t('topology.currentStep', { step: running.title })
      : completed
        ? t('topology.lastStep', { step: completed.title })
        : steps[0]?.title
  const summary =
    approval?.detail ||
    detail?.failure?.message ||
    task.failure?.message ||
    detail?.error ||
    task.error ||
    step
  const fallback = agentFallbackNotice(task.agent_fallback_reason)
  const start = Date.parse(task.started_at ?? task.created_at)
  const end = task.finished_at || terminalState(task.state)
    ? Date.parse(task.finished_at ?? task.updated_at)
    : now
  const time = formatTopologyTime(
    Number.isFinite(end - start) ? end - start : 0,
  )
  const title = taskTitle(task) || t('topology.untitled')
  const { route, source, target } = runEndpoints(task, graph)
  const relation = t(`topology.${route.relation}`)
  const status = approval
    ? t('topology.approvalPending')
    : taskProgressLabel(task)
  const toggleLabel = t(
    collapsed ? 'topology.expandFocus' : 'topology.collapseFocus',
  )
  const endpoints = `${source} → ${target}`

  return (
    <section
      ref={card}
      className="topology-focus"
      data-state={task.state}
      data-task-id={task.id}
      data-approval={!!approval}
      data-collapsed={collapsed}
      aria-label={t('topology.focusTask')}
      onPointerEnter={() => {
        if (!collapsed) onHover(true)
      }}
      onPointerLeave={() => onHover(false)}
    >
      <div className="topology-focus-header">
        {!collapsed && (
          <>
            <div className="topology-focus-status">
              <span className="topology-dot" />
              <span data-relation={route.relation} title={`${relation} · ${status}`}>
                {relationMark[route.relation]} {relation} · {status}
              </span>
            </div>
            <time>{time}</time>
            {count > 1 && (
              <div className="topology-focus-pages">
                <button
                  type="button"
                  aria-label={t('topology.previousTask')}
                  title={t('topology.previousTask')}
                  onClick={() => onPage(-1)}
                >
                  <ChevronLeft size={14} aria-hidden="true" />
                </button>
                <span aria-live="polite">
                  <span className="sr-only">
                    {t('topology.taskPosition', { index: index + 1, count })}
                  </span>
                  <span aria-hidden="true">{index + 1}/{count}</span>
                </span>
                <button
                  type="button"
                  aria-label={t('topology.nextTask')}
                  title={t('topology.nextTask')}
                  onClick={() => onPage(1)}
                >
                  <ChevronRight size={14} aria-hidden="true" />
                </button>
              </div>
            )}
          </>
        )}
        <button
          className="topology-focus-toggle"
          type="button"
          aria-expanded={!collapsed}
          aria-label={toggleLabel}
          aria-describedby={collapsed ? `${id}-caption` : undefined}
          title={toggleLabel}
          onClick={onToggle}
        >
          {collapsed ? (
            <>
              <span className="topology-dot" />
              <span id={`${id}-caption`} className="topology-focus-caption">
                {status} · {count}
              </span>
              <ChevronUp size={14} aria-hidden="true" />
            </>
          ) : (
            <ChevronDown size={14} aria-hidden="true" />
          )}
        </button>
      </div>
      {!collapsed && (
        <div className="topology-focus-body">
          <button
            className="topology-focus-main"
            type="button"
            aria-label={t('topology.inspectFocus', { title })}
            aria-describedby={[
              `${id}-endpoints`,
              summary && `${id}-summary`,
              fallback && `${id}-fallback`,
            ].filter(Boolean).join(' ')}
            title={title}
            onClick={onInspect}
          >
            <span key={task.id} className="topology-focus-content">
              <span
                id={`${id}-endpoints`}
                className="topology-focus-endpoints"
                title={endpoints}
              >
                {endpoints}
              </span>
              <span className="topology-focus-title">{title}</span>
              {summary && (
                <span
                  id={`${id}-summary`}
                  className="topology-focus-step"
                  title={summary}
                >
                  {summary}
                </span>
              )}
              {fallback && (
                <span
                  id={`${id}-fallback`}
                  className="topology-focus-fallback"
                  title={fallback}
                >
                  {fallback}
                </span>
              )}
            </span>
          </button>
        </div>
      )}
      {!collapsed && approval && (
        <div className="topology-focus-actions">
          <button type="button" onClick={() => onApproval(task, approval)}>
            {t(demo ? 'topology.simulateApproval' : 'topology.openApproval')}
          </button>
          <button
            type="button"
            aria-label={t('topology.dismissApproval')}
            title={t('topology.dismissApproval')}
            onClick={() => onDismiss(task.id, approval.request_id)}
          >
            <X size={12} aria-hidden="true" />
          </button>
        </div>
      )}
    </section>
  )
}
