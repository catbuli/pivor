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
import { CliLogo } from '@/components/cli-logo'
import { DashboardTasks } from '@/pages/dashboard/tasks'
import type { TaskTarget } from '@/lib/dashboard-alerts'
import { useEffect, useRef, type ReactNode } from 'react'
import { EmptyState } from '@/ui/components/empty-state'
import { ElapsedTime } from '@/components/shared/elapsed-time'
import { Section } from '@/components/shared/section'
import { StatusDot } from '@/ui/components/status-badge'
import { SurfaceCard } from '@/ui/components/surface-card'
import { HistoryFeedback } from '@/components/task-history-feedback'
import { Button } from '@/ui/components/button'
import { Switch } from '@/ui/components/switch'
import {
  cliState,
  cliMcpState,
  cliNames,
  type CliState,
} from '@/lib/cli-labels'
import { formatBytes } from '@/lib/format-bytes'
import { sortActiveTasks } from '@/lib/task-labels'
import { cn } from '@/lib/utils'
import type { McpConnections } from '@/lib/use-mcp-connections'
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
  onCliChange: (id: CliId, patch: Partial<CliConfig>) => void
  onCliSelect: (id: CliId) => void
  onSettings: (tab: 'service' | 'tasks') => void
  onActivity: (task?: TaskTarget) => void
  onCancel: (task: TaskRecord) => Promise<void>
}

export function DashboardPage({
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
  onCliChange,
  onCliSelect,
  onSettings,
  onActivity,
  onCancel,
}: DashboardProps) {
  const { t } = useI18n()
  const history = useTaskQuery(api.historyUsage, refreshKey)
  const clisHeading = useRef<HTMLHeadingElement>(null)
  const serviceLamp = useRef<HTMLSpanElement>(null)
  const health = snapshot.health
  const online = !offline
  const previousService = useRef({ online, id: health.instance_id })
  useEffect(() => {
    const previous = previousService.current
    previousService.current = { online, id: health.instance_id }
    const lamp = serviceLamp.current
    if (
      !lamp ||
      !online ||
      (previous.online && previous.id === health.instance_id) ||
      window.matchMedia('(prefers-reduced-motion: reduce)').matches
    )
      return
    const style = getComputedStyle(lamp)
    const feedback = lamp.animate([{ opacity: 0.55 }, { opacity: 1 }], {
      duration:
        parseFloat(style.getPropertyValue('--motion-duration-feedback')) || 180,
      easing: style.getPropertyValue('--motion-ease-arrive').trim() || 'ease-out',
    })
    return () => feedback.cancel()
  }, [online, health.instance_id])
  const detected = detectedIds.flatMap((id) =>
    settings.clis.filter((cli) => cli.id === id),
  )
  const ready = snapshot.clis.filter(
    (status) => status.config.enabled && status.startup_verified,
  ).length
  const installed = connections.clients.filter(
    (client) => client.state === 'installed',
  ).length
  const activeTasks = sortActiveTasks(tasks ?? [])
  const queued = activeTasks.filter((task) => task.state === 'queued').length

  return (
    <div className="@container space-y-6 [@media(height<40rem)]:space-y-4">
      <SurfaceCard
        className="grid grid-cols-2 p-0 @2xl:grid-cols-4"
        role="group"
        aria-label={t('dashboard.statusOverview')}
      >
        <button
          type="button"
          className="service-summary group relative flex min-w-0 cursor-pointer flex-col items-start justify-center gap-1.5 px-5 py-4 text-left @max-2xl:px-3.5 @max-2xl:py-2.5"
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
              ref={serviceLamp}
              className="service-lamp shrink-0"
              data-online={online}
              aria-hidden="true"
            />
            {online ? t('dashboard.online') : t('dashboard.offline')}
          </span>
          <span className="text-xs tabular-nums">
            {online && health.started_at ? (
              <>
                {t('service.uptime')} <ElapsedTime since={health.started_at} />
              </>
            ) : (
              `v${health.version}`
            )}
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
          label={t('dashboard.clisReady')}
          icon={<UsersRound />}
          value={<Capacity used={ready} total={detected.length} ready />}
          note={
            connections.scanError
              ? t('cli.mcpUnchecked')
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
              <span className="tabular-nums">
                {history.value?.session_count ?? '—'}
              </span>
              <span className="shrink-0 text-xs font-normal text-muted-foreground">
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

      <DashboardTasks
        clisHeading={clisHeading}
        activeTasks={activeTasks}
        loading={tasks === null}
        taskError={taskError}
        retryTasks={retryTasks}
        refreshKey={refreshKey}
        offline={offline}
        cancelling={cancelling}
        onActivity={onActivity}
        onCancel={onCancel}
      />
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
        headingRef={clisHeading}
        title={t('nav.localClis')}
        actions={
          connections.scanning
            ? t('common.scanning')
            : t('dashboard.detected', { count: detected.length })
        }
      >
        {detected.length ? (
          <SurfaceCard padding="none">
            <div className="cli-columns hidden min-h-8 items-center bg-accent text-xs font-medium text-muted-foreground @md:grid">
              <span>{t('dashboard.cli')}</span>
              <span>{t('dashboard.cliStatus')}</span>
              <span>{t('dashboard.mcpStatus')}</span>
              <span className="text-center">{t('dashboard.enabled')}</span>
            </div>
            {detected.map((cli) => {
              const status = snapshot.clis.find(
                (item) => item.config.id === cli.id,
              )
              const client = connections.clients.find(
                (item) => item.id === cli.id,
              )
              const state = cliState(cli, status)
              const mcp = cliMcpState(
                connections.scanError ? undefined : client,
              )
              const path =
                status?.config.executable === cli.executable
                  ? (status.resolved_path ??
                    client?.executable ??
                    cli.executable)
                  : cli.executable
              return (
                <div
                  key={cli.id}
                  className="cli-columns group grid items-center transition-interactive hover:bg-accent"
                >
                  <button
                    type="button"
                    className="col-span-3 grid min-w-0 cursor-pointer grid-cols-subgrid items-center gap-y-1.5 py-3 text-left"
                    aria-label={`${cliNames[cli.id]}, ${state.label}, ${mcp.label}`}
                    onClick={() => onCliSelect(cli.id)}
                  >
                    <span className="flex min-w-0 items-center gap-3 @max-md:col-span-3 @max-2xl:gap-2">
                      <CliLogo cli={cli.id} size="md" />
                      <span className="min-w-0 flex-1">
                        <span
                          className="block truncate font-semibold"
                          title={cliNames[cli.id]}
                        >
                          {cliNames[cli.id]}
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
                      <CliStatus state={state} />
                      <CliStatus state={mcp} connection />
                    </span>
                    <ChevronRight
                      className="link-arrow absolute right-3 size-4 text-muted-foreground group-hover:text-foreground"
                      aria-hidden="true"
                    />
                  </button>
                  <label
                    className="z-10 flex items-center justify-center py-2"
                    htmlFor={`quick-enabled-${cli.id}`}
                    title={t('cli.runWithCli', {
                      cli: cliNames[cli.id],
                    })}
                  >
                    <Switch
                      id={`quick-enabled-${cli.id}`}
                      aria-label={t('cli.runWithCli', {
                        cli: cliNames[cli.id],
                      })}
                      checked={cli.enabled}
                      disabled={disabled}
                      onCheckedChange={(enabled) =>
                        onCliChange(cli.id, { enabled })
                      }
                    />
                  </label>
                </div>
              )
            })}
          </SurfaceCard>
        ) : (
          <EmptyState
            preset="panel"
            title={
              connections.scanning
                ? t('dashboard.detectingClis')
                : t('dashboard.noClis')
            }
            icon={<Plug className="size-6" />}
            action={
              <Button
                type="button"
                size="sm"
                preset="outline"
                onClick={() => onCliSelect(settings.clis[0]?.id ?? 'codex')}
              >
                {t('dashboard.configurePaths')}
              </Button>
            }
          />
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
      <span className="shrink-0 tabular-nums">{used ?? '—'}</span>
      <span className="shrink-0 whitespace-nowrap text-xs font-normal text-muted-foreground tabular-nums">
        / {total}
      </span>
      {total > 0 && (
        <span
          aria-hidden="true"
          className="ml-auto flex h-2.5 w-12 shrink-0 items-stretch gap-0.5 self-center @max-2xl:hidden"
        >
          {Array.from({ length: total }, (_, index) => (
            <span
              key={index}
              className={cn(
                'min-w-0 flex-1 rounded-sm transition-colors duration-(--motion-duration-feedback) ease-(--motion-ease-settle)',
                used !== null && index < used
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
    'overview-metric group flex min-h-24 min-w-0 flex-col justify-center gap-1.5 px-5 py-4 wrap-anywhere @max-2xl:min-h-22 @max-2xl:px-3.5 @max-2xl:py-2.5'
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

function CliStatus({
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
