import { useI18n } from '@/i18n'
import {
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import {
  ChevronDown,
  ChevronRight,
  CircleAlert,
  MessageSquareText,
  Terminal,
} from 'lucide-react'
import { Tabs } from 'radix-ui'
import { api, errorMessage } from '@/api'
import type {
  ApprovalDecision,
  CliAccountAuth,
  CliId,
  TaskApproval,
  TaskRecord,
} from '@/bindings'
import { CopyButton } from '@/components/shared/copy-button'
import { KeyValueList } from '@/components/shared/key-value-list'
import { Section } from '@/components/shared/section'
import { TaskExecutionSetting, taskTextClass } from './history'
import { TaskProgress, TaskActivityLink } from './progress'
import { TaskDiffPanel } from '@/pages/activity/diff-panel'
import { Alert, AlertDescription, AlertTitle } from '@/ui/components/alert'
import { Button } from '@/ui/components/button'
import { cliNames } from '@/lib/cli-labels'
import {
  dismissAlert,
  readDismissedAlerts,
  type DashboardAlert,
} from '@/lib/dashboard-alerts'
import {
  approvalSandbox,
  approvalStatus,
  isTaskActive,
  permissionSource,
  taskPermission,
  taskTime,
} from '@/lib/task-labels'
import { cn } from '@/lib/utils'

export type TaskActions = {
  offline: boolean
  cancelling: string | null
  onCancel: (task: TaskRecord) => Promise<void>
}

const outputChanged = Symbol()
const panelClass = 'min-w-0 px-4 py-5'
const proseClass =
  'whitespace-pre-wrap wrap-anywhere font-sans text-sm leading-relaxed select-text'

function ApprovalCard({
  task,
  approval,
  offline,
}: {
  task: TaskRecord
  approval: TaskApproval
  offline: boolean
}) {
  const { t } = useI18n()
  const [sending, setSending] = useState(false)
  const [sent, setSent] = useState(false)
  const [error, setError] = useState('')
  const status = approvalStatus(task, approval, sent)
  const pending = status === 'pending'
  const sandbox = approvalSandbox(task)
  const pendingHeight = useRef(0)
  const summary = useRef<HTMLDivElement>(null)
  const capturePendingHeight = useCallback((element: HTMLElement | null) => {
    if (!element) return
    return () => {
      pendingHeight.current = element.offsetHeight
    }
  }, [])

  useLayoutEffect(() => {
    const element = summary.current
    const previousHeight = pendingHeight.current
    if (pending || !element || !previousHeight) return
    pendingHeight.current = 0
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return
    const style = getComputedStyle(element)
    const feedback = element.animate(
      [
        { height: `${previousHeight}px`, opacity: 0.7 },
        { height: `${element.offsetHeight}px`, opacity: 1 },
      ],
      {
        duration:
          parseFloat(style.getPropertyValue('--motion-duration-feedback')) || 180,
        easing:
          style.getPropertyValue('--motion-ease-settle').trim() || 'ease-out',
      },
    )
    return () => feedback.cancel()
  }, [pending])

  const submit = async (decision: ApprovalDecision) => {
    if (sending || status !== 'pending') return
    setSending(true)
    setError('')
    try {
      await api.answerApproval(task.id, {
        request_id: approval.request_id,
        decision,
      })
      setSent(true)
    } catch (e) {
      setError(errorMessage(e))
    } finally {
      setSending(false)
    }
  }
  const label = t(`approval.${approval.kind}`)
  if (!pending)
    return (
      <div
        ref={summary}
        className="flex items-start justify-between gap-2 text-xs text-muted-foreground"
        role="status"
      >
        <span>{label}</span>
        <span>{t(`approval.${status}`)}</span>
      </div>
    )
  return (
    <Section
      ref={capturePendingHeight}
      headingLevel="h3"
      icon={CircleAlert}
      title={label}
      className="rounded-xl bg-background px-4 py-3"
    >
      <div className="space-y-2 text-xs">
        <p className="wrap-anywhere select-text">
          {task.execution_cwd ?? task.cwd} · {taskPermission(task.permission)}
        </p>
        {sandbox && (
          <p className="text-muted-foreground">{sandbox.grant}</p>
        )}
        <pre
          tabIndex={0}
          className="max-h-64 overflow-auto rounded-md bg-muted p-3 whitespace-pre-wrap wrap-anywhere select-text"
        >
          {approval.detail}
        </pre>
        <p className="text-muted-foreground">
          {t('approval.expiry', {
            time: new Date(approval.expires_at).toLocaleTimeString(),
          })}
        </p>
        {error && (
          <p role="alert" className="text-danger">
            {error}
          </p>
        )}
        <div className="flex justify-end gap-2">
          <Button
            type="button"
            size="sm"
            preset="outline"
            disabled={offline || sending}
            onClick={() => void submit('deny')}
          >
            {t('approval.deny')}
          </Button>
          <Button
            type="button"
            size="sm"
            disabled={offline || sending}
            onClick={() => void submit('approve_once')}
          >
            {t('approval.approve_once')}
          </Button>
        </div>
      </div>
    </Section>
  )
}

function PromptCard({ prompt }: { prompt: string }) {
  const { t } = useI18n()
  const [expanded, setExpanded] = useState(false)
  const [clipped, setClipped] = useState(false)
  const content = useRef<HTMLPreElement>(null)

  useEffect(() => {
    const element = content.current
    if (!element || expanded) return
    const measure = () =>
      setClipped(element.scrollHeight > element.clientHeight)
    const observer = new ResizeObserver(measure)
    measure()
    observer.observe(element)
    return () => observer.disconnect()
  }, [prompt, expanded])

  return (
    <Section
      headingLevel="h3"
      className="rounded-xl bg-background px-4 py-3"
      title={t('round.prompt')}
      icon={MessageSquareText}
      actions={
        <>
          {(clipped || expanded) && (
            <Button
              type="button"
              size="xs"
              preset="ghost"
              aria-expanded={expanded}
              aria-controls="task-prompt"
              onClick={() => setExpanded((current) => !current)}
            >
              <ChevronDown
                className={cn(
                  'transition-disclosure',
                  expanded && 'rotate-180',
                )}
              />
              {expanded ? t('common.collapse') : t('common.expand')}
            </Button>
          )}
          <CopyButton text={prompt} label={t('round.promptLabel')} />
        </>
      }
    >
      <pre
        id="task-prompt"
        ref={content}
        className={cn(proseClass, !expanded && 'line-clamp-4')}
        tabIndex={0}
        aria-label={t('round.prompt')}
      >
        {prompt}
      </pre>
    </Section>
  )
}

function TaskMetadata({ task }: { task: TaskRecord }) {
  const { t } = useI18n()
  const context = task.permission_context
  const sandbox = context?.codex_sandbox
  return (
    <>
      <Section headingLevel="h3" title={t('round.identity')}>
        <KeyValueList
          layout="list"
          items={[
            {
              label: t('session.id'),
              value: task.session_id,
              mono: true,
              copy: task.session_id,
            },
            {
              label: t('round.taskId'),
              value: task.id,
              mono: true,
              copy: task.id,
            },
            ...(task.handoff
              ? [
                  {
                    label: t('handoff.sessionId'),
                    value: task.handoff.source_session_id,
                    mono: true,
                    copy: task.handoff.source_session_id,
                  },
                  {
                    label: t('handoff.taskId'),
                    value: task.handoff.source_task_id,
                    mono: true,
                    copy: task.handoff.source_task_id,
                  },
                ]
              : []),
          ]}
        />
      </Section>
      <Section headingLevel="h3" title={t('round.execution')}>
        <KeyValueList
          layout="list"
          className="*:items-center"
          items={[
            { label: t('round.caller'), value: task.caller ?? '—' },
            {
              label: t('cli.permissions'),
              value: taskPermission(task.permission),
            },
            {
              label: t('round.permissionSource'),
              value: permissionSource(task),
            },
            ...(context
              ? [
                  {
                    label: t('round.configuredPermission'),
                    value: taskPermission(context.configured),
                  },
                  {
                    label: t('round.nativeMode'),
                    value: context.native_mode ?? t('round.hermesMode'),
                  },
                  ...(approvalSandbox(task)?.rows ?? []),
                ]
              : []),
            ...(sandbox
              ? [
                  {
                    label: t('round.networkAccess'),
                    value: t(
                      sandbox.network_access
                        ? 'round.networkOn'
                        : 'round.networkOff',
                    ),
                  },
                  {
                    label: t('round.writableRoots'),
                    value: String(sandbox.writable_root_count),
                  },
                ]
              : []),
            {
              label: t('round.created'),
              value: (
                <time dateTime={task.created_at}>
                  {taskTime(task.created_at)}
                </time>
              ),
            },
            {
              label: t('round.updated'),
              value: (
                <time dateTime={task.updated_at}>
                  {taskTime(task.updated_at)}
                </time>
              ),
            },
            { label: t('round.exitCode'), value: task.exit_code ?? '—' },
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
              label: t('round.reasoningEffort'),
              value: (
                <TaskExecutionSetting
                  requested={task.reasoning_effort}
                  resolved={task.resolved_reasoning_effort}
                />
              ),
            },
          ]}
        />
      </Section>
      <Section headingLevel="h3" title={t('round.workspace')}>
        <KeyValueList
          layout="list"
          items={[
            {
              label: t('common.workingDirectory'),
              value: task.cwd,
              mono: true,
              copy: task.cwd,
            },
            ...[
              {
                label: t('round.executionCwd'),
                value:
                  task.execution_cwd !== task.cwd
                    ? task.execution_cwd
                    : undefined,
              },
              { label: t('round.worktreeBranch'), value: task.worktree_branch },
              { label: t('round.worktreePath'), value: task.worktree_path },
            ].flatMap(({ label, value }) =>
              value ? [{ label, value, copy: value, mono: true }] : [],
            ),
            ...(task.files?.length
              ? [
                  {
                    label: t('round.files'),
                    value: (
                      <ul className="space-y-1">
                        {task.files.map((path, index) => (
                          <li key={`${index}:${path}`}>
                            <code>{path}</code>
                          </li>
                        ))}
                      </ul>
                    ),
                    copy: task.files.join('\n'),
                  },
                ]
              : []),
          ]}
        />
      </Section>
    </>
  )
}

export const TaskRound = memo(function TaskRound({
  task,
  alert,
  offline,
  sessionActive,
  onProgress,
  accountAuth,
  onOpenCliAccount,
  onOpenOwner,
}: {
  task: TaskRecord
  alert?: DashboardAlert
  offline: boolean
  sessionActive: boolean
  onProgress: () => void
  accountAuth: CliAccountAuth | null
  onOpenCliAccount: (id: CliId) => void
  onOpenOwner?: () => void
}) {
  const { t } = useI18n()
  const [dismissed, setDismissed] = useState(
    () => !!alert && readDismissedAlerts().includes(task.id),
  )
  const failureHeading = useRef<HTMLDivElement>(null)
  const [pages, setPages] = useState<{
    text: string
    nextOffset: number | null
    total: number
  } | null>(null)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState<string | typeof outputChanged>('')
  const total = task.output_total_bytes
  const outputPages = pages && pages.total === total ? pages : null
  const output = task.output + (outputPages?.text ?? '')
  const nextOffset = outputPages
    ? outputPages.nextOffset
    : (task.output_next_offset ?? null)
  const loadedBytes =
    nextOffset ?? total ?? new TextEncoder().encode(output).length

  const loadMore = async () => {
    if (nextOffset === null || loading) return
    setLoading(true)
    setError('')
    try {
      const page = await api.taskView(task.id, {
        offset: nextOffset,
        after_sequence: task.events.at(-1)?.sequence,
      })
      if (
        page.output_offset !== nextOffset ||
        page.output_total_bytes == null ||
        page.output_total_bytes !== total
      ) {
        setError(outputChanged)
        return
      }
      setPages({
        text: (outputPages?.text ?? '') + page.output,
        nextOffset: page.output_next_offset ?? null,
        total: page.output_total_bytes,
      })
    } catch (error) {
      setError(errorMessage(error))
    } finally {
      setLoading(false)
    }
  }

  const failure = task.failure
  const validation = task.validation
  const failureTitle =
    failure && failure.category !== 'unknown'
      ? t(`failure.${failure.category}`)
      : task.state === 'interrupted'
        ? t('round.interruptionReason')
        : t('round.failureReason')
  const fallbackError =
    task.state === 'interrupted' ? t('round.interrupted') : t('round.failed')
  const byteCount =
    total == null
      ? t('round.loadedBytes', { loaded: loadedBytes })
      : t('round.loadedTotal', { loaded: loadedBytes, total })

  return (
    <>
      <Tabs.Content value="overview" className={cn(panelClass, 'space-y-5')}>
        {task.approvals?.map((approval) => (
          <ApprovalCard
            key={approval.request_id}
            approval={approval}
            task={task}
            offline={offline}
          />
        ))}
        {(failure ||
          task.error ||
          ['failed', 'interrupted'].includes(task.state)) && (
          <Alert
            preset="destructive"
            className="border-transparent bg-danger-subtle"
          >
            <CircleAlert aria-hidden="true" />
            <AlertTitle
              ref={failureHeading}
              tabIndex={-1}
              className="flex flex-wrap items-baseline gap-x-2"
            >
              {failureTitle}
              {failure && (
                <span className="text-xs font-normal select-text">
                  {[
                    failure.source === 'cli' ? 'CLI' : 'Pivor',
                    failure.http_status && `HTTP ${failure.http_status}`,
                    failure.code,
                  ]
                    .filter(Boolean)
                    .join(' · ')}
                </span>
              )}
            </AlertTitle>
            <AlertDescription className="whitespace-pre-wrap">
              {alert === 'stop' && (
                <p className="font-medium">
                  {t(
                    task.cli_id === 'hermes'
                      ? 'service.verifyHermes'
                      : 'dashboard.verifyStop',
                  )}
                </p>
              )}
              {task.error || failure?.message || fallbackError}
              {task.error &&
                failure?.message &&
                failure.message !== failureTitle &&
                !task.error.includes(failure.message) && (
                  <p>{failure.message}</p>
                )}
              {failure?.category === 'authentication' && (
                <div className="mt-2 space-y-2">
                  <p>
                    {accountAuth === 'zcode_coding_plan'
                      ? t('zcode.taskAuthHint')
                      : t('cli.taskAuthHint', { cli: cliNames[task.cli_id] })}
                  </p>
                  {accountAuth === 'zcode_coding_plan' && api.native && (
                    <Button
                      type="button"
                      preset="outline"
                      size="xs"
                      onClick={() => onOpenCliAccount(task.cli_id)}
                    >
                      {t('zcode.authorizationSettings')}
                    </Button>
                  )}
                </div>
              )}
              {alert && !dismissed && (
                <Button
                  type="button"
                  preset="outline"
                  size="xs"
                  className="mt-1"
                  onClick={() => {
                    dismissAlert(task.id)
                    setDismissed(true)
                    failureHeading.current?.focus({ preventScroll: true })
                  }}
                >
                  {t('dashboard.dismiss')}
                </Button>
              )}
            </AlertDescription>
          </Alert>
        )}
        <PromptCard prompt={task.prompt} />
        <Section
          headingLevel="h3"
          title={t('round.result')}
          icon={Terminal}
          actions={
            !!output && (
              <>
                {nextOffset === null && (
                  <span className="max-w-40 truncate" title={byteCount}>
                    {byteCount}
                  </span>
                )}
                <CopyButton text={output} label={t('round.resultLabel')} />
              </>
            )
          }
        >
          <div className="space-y-3">
            {validation && (
              <div className="wrap-anywhere text-sm">
                <p className="font-medium">
                  {t(`round.validation.${validation.status}`)}
                </p>
                {validation.status === 'invalid' && (
                  <p className="select-text text-xs text-muted-foreground">
                    <code>#{validation.path}</code>
                    {' · '}
                    {validation.reason === 'not_json'
                      ? t('round.validation.notJson')
                      : t('round.validation.keyword', {
                          keyword: validation.reason,
                        })}
                  </p>
                )}
              </div>
            )}
            {output ? (
              <pre
                className={proseClass}
                tabIndex={0}
                aria-label={t('round.output')}
              >
                {output}
              </pre>
            ) : (
              <p className="text-sm text-muted-foreground" role="status">
                {isTaskActive(task.state)
                  ? t('round.waitingForOutput')
                  : t('round.emptyOutput')}
              </p>
            )}
            {nextOffset !== null && (
              <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground tabular-nums">
                <span role="status">{byteCount}</span>
                <Button
                  type="button"
                  preset="outline"
                  size="xs"
                  disabled={offline || loading}
                  onClick={() => void loadMore()}
                >
                  {loading ? t('common.loading') : t('round.moreOutput')}
                </Button>
              </div>
            )}
            {error && (
              <p
                role="alert"
                className="wrap-anywhere select-text text-xs text-danger"
              >
                {t('round.loadFailed', {
                  error:
                    error === outputChanged ? t('round.outputChanged') : error,
                })}
              </p>
            )}
            {task.output_truncated && task.output_next_offset == null && (
              <p className="text-xs text-muted-foreground">
                {t('round.truncated')}
              </p>
            )}
            {isTaskActive(task.state) && (
              <TaskActivityLink task={task} onOpen={onProgress} />
            )}
          </div>
        </Section>
        {task.kind !== 'context_summary' && (
          <TaskDiffPanel
            id={task.id}
            finished={!isTaskActive(task.state)}
            worktreeSessionId={task.worktree_path ? task.session_id : null}
            onOpenOwner={onOpenOwner}
            offline={offline}
            sessionActive={sessionActive}
          />
        )}
      </Tabs.Content>
      <Tabs.Content value="progress" className={panelClass}>
        <TaskProgress task={task} />
      </Tabs.Content>
      <Tabs.Content value="metadata" className={cn(panelClass, 'space-y-5')}>
        <TaskMetadata task={task} />
        <details className="group rounded-xl bg-background">
          <summary className="flex cursor-pointer list-none items-center gap-2 rounded-xl px-4 py-3 text-sm font-medium">
            <ChevronRight
              className="size-3.5 transition-disclosure group-open:rotate-90"
              aria-hidden="true"
            />
            {t('round.rawEventCount', { count: task.events.length })}
          </summary>
          <pre
            className={cn(taskTextClass, 'border-t border-border p-4')}
            tabIndex={0}
            aria-label={t('round.rawEventsLabel')}
          >
            {task.events
              .map(
                (event) => `[${event.sequence} | ${event.kind}] ${event.text}`,
              )
              .join('\n') || t('round.noEvents')}
          </pre>
        </details>
      </Tabs.Content>
    </>
  )
})
