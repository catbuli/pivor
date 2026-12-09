import { useI18n } from '@/i18n'
import {
  Activity,
  ArrowUpRight,
  ChevronRight,
  CircleCheck,
  HardDrive,
  Plug,
  Unplug,
  UsersRound,
  Terminal,
  Server,
} from 'lucide-react'
import { api, type Snapshot } from '@/api'
import type { CliConfig, CliId, Settings, TaskRecord } from '@/bindings'
import { AgentLogo } from '@/components/agent-logo'
import type { ReactNode } from 'react'
import { EmptyState } from '@/components/shared/empty-state'
import { Section } from '@/components/shared/section'
import { StatusDot } from '@/components/shared/status-badge'
import { SurfaceCard } from '@/components/shared/surface-card'
import {
  HistoryFeedback,
  TaskCancelButton,
  TaskListRow,
  taskListTime,
} from '@/components/task-history-parts'
import { Button } from '@/components/ui/button'
import { Switch } from '@/components/ui/switch'
import {
  agentCliState,
  agentMcpState,
  cliNames,
  type CliState,
} from '@/lib/cli-labels'
import { formatBytes } from '@/lib/format-bytes'
import { duration } from '@/lib/task-progress'
import { sortActiveTasks } from '@/lib/task-labels'
import { cn } from '@/lib/utils'
import type { McpConnections } from '@/lib/use-mcp-connections'
import { useNow } from '@/lib/use-now'
import { useTaskQuery } from '@/lib/use-task-query'

type DashboardProps = {
  snapshot: Snapshot
  tasks: TaskRecord[] | null
  taskError: string
  retryTasks: () => void
  settings: Settings
  connections: McpConnections
  detectedIds: CliId[]
  disabled: boolean
  offline: boolean
  refreshKey: number
  cancelling: string | null
  onAgentChange: (id: CliId, patch: Partial<CliConfig>) => void
  onAgentSelect: (id: CliId) => void
  onSettings: (tab: 'service' | 'tasks') => void
  onActivity: (task?: TaskRecord) => void
  onCancel: (task: TaskRecord) => Promise<void>
}

export function Dashboard({
  snapshot,
  tasks,
  taskError,
  retryTasks,
  settings,
  connections,
  detectedIds,
  disabled,
  offline,
  refreshKey,
  cancelling,
  onAgentChange,
  onAgentSelect,
  onSettings,
  onActivity,
  onCancel,
}: DashboardProps) {
  const { t } = useI18n()
  const history = useTaskQuery(api.historyUsage, refreshKey)
  const now = useNow()
  const health = snapshot.health
  const online = !offline
  const detected = detectedIds.flatMap((id) =>
    settings.agents.filter((agent) => agent.id === id),
  )
  const ready = snapshot.agents.filter(
    (status) => status.config.enabled && status.startup_verified,
  ).length
  const installed = connections.clients.filter(
    (client) => client.state === 'installed',
  ).length
  const activeTasks = sortActiveTasks(tasks ?? [])
  const queued = activeTasks.filter((task) => task.state === 'queued').length

  return (
    <div className="@container space-y-6">
      <SurfaceCard
        className="grid grid-cols-2 p-0 @2xl:grid-cols-4"
        role="group"
        aria-label={t('dashboard.statusOverview')}
      >
        <button
          type="button"
          className="service-summary group relative flex min-w-0 cursor-pointer flex-col items-start justify-center gap-1.5 px-5 py-4 text-left @max-2xl:px-3.5"
          onClick={() => onSettings('service')}
        >
          <span className="flex w-full items-center gap-1.5 text-xs font-medium">
            <Server className="size-3.5" aria-hidden="true" />
            {t('service.title')}
            <ArrowUpRight
              className="link-arrow ml-auto size-3.5"
              aria-hidden="true"
            />
          </span>
          <span className="flex items-center gap-2.5 text-xl font-semibold">
            <span
              className="service-lamp"
              data-online={online}
              aria-hidden="true"
            />
            {online ? t('dashboard.online') : t('dashboard.offline')}
          </span>
          <span className="text-xs tabular-nums">
            {online && health.started_at
              ? `${t('service.uptime')} ${duration(now - Date.parse(health.started_at))}`
              : `v${health.version}`}
          </span>
        </button>
        <Metric
          label={t('dashboard.concurrency')}
          icon={<Activity />}
          onClick={() => onActivity()}
          value={
            <Capacity
              used={tasks ? activeTasks.length - queued : null}
              total={snapshot.settings.max_concurrent_tasks}
            />
          }
          note={tasks ? t('dashboard.queued', { count: queued }) : undefined}
        />
        <Metric
          label={t('dashboard.agentsReady')}
          icon={<UsersRound />}
          value={<Capacity used={ready} total={detected.length} ready />}
          note={
            connections.scanError
              ? t('agent.mcpUnchecked')
              : connections.scanning
                ? t('common.scanning')
                : t('dashboard.connectedCount', { count: installed })
          }
        />
        <Metric
          label={t('dashboard.sessionsStorage')}
          icon={<HardDrive />}
          value={
            <>
              {history.value?.session_count ?? '—'}
              <span className="text-xs font-normal text-muted-foreground">
                {t('dashboard.sessions')}
              </span>
            </>
          }
          note={
            history.error
              ? t('dashboard.storageFailed')
              : history.value
                ? formatBytes(
                    history.value.database_bytes + history.value.log_bytes,
                  )
                : t('common.loading')
          }
          onClick={() => onSettings('tasks')}
        />
      </SurfaceCard>

      {connections.scanError && !offline && (
        <HistoryFeedback
          loading={connections.scanning}
          error={connections.scanError}
          label={t('mcp.title')}
          onRetry={() => void connections.scan()}
        />
      )}
      <Section
        icon={Terminal}
        title={t('nav.localAgents')}
        actions={
          connections.scanning
            ? t('common.scanning')
            : t('dashboard.detected', { count: detected.length })
        }
      >
        {detected.length ? (
          <SurfaceCard padding="none">
            <div className="agent-columns hidden min-h-8 items-center bg-accent text-xs font-medium text-muted-foreground @md:grid">
              <span>{t('dashboard.agent')}</span>
              <span>{t('dashboard.cliStatus')}</span>
              <span>{t('dashboard.mcpStatus')}</span>
              <span className="text-center">{t('dashboard.enabled')}</span>
            </div>
            {detected.map((agent) => {
              const status = snapshot.agents.find(
                (item) => item.config.id === agent.id,
              )
              const client = connections.clients.find(
                (item) => item.id === agent.id,
              )
              const cli = agentCliState(agent, status)
              const mcp = agentMcpState(
                connections.scanError ? undefined : client,
              )
              const path =
                status?.config.executable === agent.executable
                  ? (status.resolved_path ??
                    client?.executable ??
                    agent.executable)
                  : agent.executable
              return (
                <div
                  key={agent.id}
                  className="agent-columns group grid items-center transition-interactive hover:bg-accent"
                >
                  <button
                    type="button"
                    className="col-span-3 grid min-w-0 cursor-pointer grid-cols-subgrid items-center gap-y-1.5 py-3 text-left"
                    aria-label={`${cliNames[agent.id]}, ${cli.label}, ${mcp.label}`}
                    onClick={() => onAgentSelect(agent.id)}
                  >
                    <span className="flex min-w-0 items-center gap-3 @max-md:col-span-3 @max-2xl:gap-2">
                      <AgentLogo agent={agent.id} size="md" />
                      <span className="min-w-0 flex-1">
                        <span
                          className="block truncate font-semibold"
                          title={cliNames[agent.id]}
                        >
                          {cliNames[agent.id]}
                        </span>
                        <code
                          className="block truncate text-xs text-muted-foreground"
                          title={path}
                        >
                          {path}
                        </code>
                      </span>
                    </span>
                    <span className="col-span-3 grid grid-cols-subgrid @md:col-span-2 @max-md:flex @max-md:flex-wrap @max-md:items-center @max-md:gap-x-2 @max-md:gap-y-1 @max-md:pl-9">
                      <AgentStatus state={cli} />
                      <AgentStatus state={mcp} connection />
                    </span>
                    <ChevronRight
                      className="link-arrow absolute right-3 size-4 text-muted-foreground group-hover:text-foreground"
                      aria-hidden="true"
                    />
                  </button>
                  <label
                    className="z-10 flex items-center justify-center py-2"
                    htmlFor={`quick-enabled-${agent.id}`}
                    title={t('agent.runWithAgent', {
                      agent: cliNames[agent.id],
                    })}
                  >
                    <Switch
                      id={`quick-enabled-${agent.id}`}
                      aria-label={t('agent.runWithAgent', {
                        agent: cliNames[agent.id],
                      })}
                      checked={agent.enabled}
                      disabled={disabled}
                      onCheckedChange={(enabled) =>
                        onAgentChange(agent.id, { enabled })
                      }
                    />
                  </label>
                </div>
              )
            })}
          </SurfaceCard>
        ) : (
          <EmptyState
            variant="panel"
            title={
              connections.scanning
                ? t('dashboard.detectingAgents')
                : t('dashboard.noAgents')
            }
            icon={<Plug className="size-6" />}
            action={
              <Button
                type="button"
                size="sm"
                variant="outline"
                onClick={() => onAgentSelect(settings.agents[0]?.id ?? 'codex')}
              >
                {t('dashboard.configurePaths')}
              </Button>
            }
          />
        )}
      </Section>

      <Section
        icon={Activity}
        title={t('dashboard.activeTasks')}
        actions={
          <Button
            type="button"
            size="xs"
            variant="ghost"
            onClick={() => onActivity()}
          >
            {t('dashboard.historyLink')}
            <ArrowUpRight />
          </Button>
        }
      >
        {(!tasks || taskError) && (
          <HistoryFeedback
            loading={!taskError}
            error={taskError}
            label={t('dashboard.activeTasks')}
            onRetry={retryTasks}
          />
        )}
        {activeTasks.length ? (
          <SurfaceCard padding="none">
            {activeTasks.map((task) => (
              <TaskListRow
                key={task.id}
                agent={task.cli_id}
                title={task.prompt}
                state={task.state}
                cwd={task.cwd}
                time={taskListTime(task.updated_at, now, task)}
                metadata={
                  <span aria-hidden="true">{cliNames[task.cli_id]}</span>
                }
                onOpen={() => onActivity(task)}
                action={
                  <TaskCancelButton
                    task={task}
                    offline={offline}
                    cancelling={cancelling}
                    onCancel={onCancel}
                    compact
                  />
                }
              />
            ))}
          </SurfaceCard>
        ) : (
          tasks &&
          !taskError && (
            <EmptyState
              className="py-0 pl-6.5"
              title={t('dashboard.noActiveTasks')}
            />
          )
        )}
      </Section>
    </div>
  )
}

function Capacity({
  used,
  total,
  ready = false,
}: {
  used: number | null
  total: number
  ready?: boolean
}) {
  return (
    <>
      {used ?? '—'}
      <span className="text-xs font-normal text-muted-foreground">
        / {total}
      </span>
      {used !== null && total > 0 && (
        <span
          aria-hidden="true"
          className="ml-auto flex h-2.5 w-12 shrink-0 items-stretch gap-0.5 self-center @max-2xl:hidden"
        >
          {Array.from({ length: total }, (_, index) => (
            <span
              key={index}
              className={cn(
                'flex-1 rounded-sm transition-interactive',
                index < used
                  ? ready
                    ? 'bg-success-fill'
                    : 'bg-info'
                  : 'bg-input',
              )}
            />
          ))}
        </span>
      )}
    </>
  )
}

function Metric({
  label,
  icon,
  value,
  note,
  onClick,
}: {
  label: string
  icon: ReactNode
  value: ReactNode
  note?: string
  onClick?: () => void
}) {
  const content = (
    <>
      <span className="flex items-center gap-1.5 text-xs font-medium text-muted-foreground [&>svg]:size-3.5">
        {icon}
        {label}
        {onClick && (
          <ArrowUpRight className="link-arrow ml-auto" aria-hidden="true" />
        )}
      </span>
      <span className="flex min-h-6 w-full items-baseline gap-1.5 text-xl font-semibold tabular-nums">
        {value}
      </span>
      {note && (
        <span
          className="truncate text-xs text-muted-foreground tabular-nums"
          title={note}
        >
          {note}
        </span>
      )}
    </>
  )
  const layout =
    'overview-metric group flex min-h-24 min-w-0 flex-col justify-center gap-1.5 px-5 py-4 wrap-anywhere @max-2xl:px-3.5'
  if (onClick) {
    return (
      <button
        type="button"
        className={cn(
          layout,
          'cursor-pointer text-left transition-interactive hover:bg-accent',
        )}
        onClick={onClick}
      >
        {content}
      </button>
    )
  }
  return <div className={layout}>{content}</div>
}

function AgentStatus({
  state: { tone, label, shortLabel },
  connection = false,
}: {
  state: CliState
  connection?: boolean
}) {
  const Icon = connection ? (tone === 'muted' ? Unplug : Plug) : CircleCheck
  return (
    <span
      title={label}
      className={cn(
        'flex min-w-0 items-center gap-1.5 text-xs font-medium wrap-anywhere',
        {
          success: 'text-success',
          muted: 'text-muted-foreground',
          warning: 'text-warning',
          danger: 'text-danger',
          info: 'text-info',
        }[tone],
      )}
    >
      {tone === 'success' || (connection && tone === 'muted') ? (
        <Icon className="size-3.5 shrink-0" aria-hidden="true" />
      ) : (
        <StatusDot tone={tone} />
      )}
      {shortLabel ?? label}
    </span>
  )
}
