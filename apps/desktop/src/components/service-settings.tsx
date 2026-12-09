import { useI18n, type MessageKey } from '@/i18n'
import { StatusBadge } from '@/components/shared/status-badge'
import { ConfirmDialog } from '@/components/shared/confirm-dialog'
import { KeyValueList } from '@/components/shared/key-value-list'
import { Section } from '@/components/shared/section'
import { SurfaceCard } from '@/components/shared/surface-card'
import { useEffect, useRef, useState } from 'react'
import {
  FileText,
  FolderOpen,
  LoaderCircle,
  Play,
  RotateCw,
  Server,
  Square,
  TriangleAlert,
} from 'lucide-react'
import { api, errorMessage } from '@/api'
import type { ServiceStatus } from '@/bindings'
import { cliNames } from '@/lib/cli-labels'
import { isTaskActive, taskStateName } from '@/lib/task-labels'
import { duration } from '@/lib/task-progress'
import { useNow } from '@/lib/use-now'
import { useTaskQuery } from '@/lib/use-task-query'
import { useToast } from '@/lib/use-toast'
import { Button } from '@/components/ui/button'
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert'

type Confirmation = { action: 'stop' | 'restart'; status: ServiceStatus }

export function ServiceSettings({
  refreshKey,
  onChanged,
}: {
  refreshKey: number
  onChanged: () => void
}) {
  const { t } = useI18n()
  const { value, error, loading, retry } = useTaskQuery(
    api.serviceStatus,
    refreshKey,
  )
  const desktop = useTaskQuery(api.desktopVersion, 0, 'manual')
  const [confirmation, setConfirmation] = useState<Confirmation | null>(null)
  const [busy, setBusy] = useState<MessageKey | ''>('')
  const notify = useToast()
  const now = useNow()
  const title = useRef<HTMLHeadingElement>(null)
  const actionButton = useRef<HTMLButtonElement | null>(null)
  const [restoreFocus, setRestoreFocus] = useState(false)

  useEffect(() => {
    if (!restoreFocus || busy || loading || confirmation) return
    const button = actionButton.current
    if (button?.isConnected && !button.disabled) button.focus()
    else title.current?.focus()
    setRestoreFocus(false)
  }, [restoreFocus, busy, loading, confirmation])
  const online = !!value && !error
  const health = value?.health
  const desktopVersion = desktop.value
  const versionMismatch =
    online && health && desktopVersion && health.version !== desktopVersion
  const active =
    confirmation?.status.recent_tasks.filter((task) =>
      isTaskActive(task.state),
    ) ?? []

  const prepare = async (action: 'stop' | 'restart') => {
    setBusy('service.checkingTasks')
    try {
      setConfirmation({ action, status: await api.serviceStatus() })
    } catch (error) {
      notify({ tone: 'error', message: errorMessage(error) })
      retry()
    } finally {
      setBusy('')
    }
  }

  const control = async (action: 'start' | 'stop' | 'restart') => {
    setBusy(
      action === 'start'
        ? 'service.starting'
        : action === 'stop'
          ? 'service.stopping'
          : 'service.restarting',
    )
    try {
      await api.controlService(
        action,
        confirmation
          ? {
              instance_id: confirmation.status.health.instance_id,
              active_task_ids: active.map((task) => task.id),
            }
          : undefined,
      )
      setConfirmation(null)
      notify({
        tone: 'success',
        message: () =>
          action === 'stop'
            ? t('service.stopped')
            : action === 'restart'
              ? t('service.restarted')
              : t('service.started'),
      })
      onChanged()
      retry()
    } catch (error) {
      notify({ tone: 'error', message: errorMessage(error) })
      setConfirmation(null)
      retry()
    } finally {
      setBusy('')
    }
  }

  const restartButton = (
    <Button
      type="button"
      size="sm"
      variant="outline"
      disabled={!api.native || !!busy}
      onClick={(event) => {
        actionButton.current = event.currentTarget
        void prepare('restart')
      }}
    >
      <RotateCw />
      {t('service.restart')}
    </Button>
  )

  return (
    <div className="space-y-6">
      <Section
        icon={Server}
        title={t('service.title')}
        headingRef={title}
        actions={
          <StatusBadge tone={loading ? 'muted' : online ? 'success' : 'danger'}>
            {loading
              ? t('service.loading')
              : online
                ? t('service.connected')
                : t('service.disconnected')}
          </StatusBadge>
        }
      >
        <div className="space-y-2">
          {error && (
            <Alert variant="destructive">
              <AlertDescription>
                {error}{' '}
                <Button size="xs" variant="link" type="button" onClick={retry}>
                  {t('service.reconnect')}
                </Button>
              </AlertDescription>
            </Alert>
          )}
          {versionMismatch && (
            <Alert>
              <TriangleAlert />
              <AlertTitle className="line-clamp-none text-warning">
                {t('service.versionMismatch')}
              </AlertTitle>
              <AlertDescription className="gap-2">
                <p className="wrap-anywhere">
                  {t('service.versions', {
                    service: health.version,
                    desktop: desktopVersion,
                  })}
                </p>
                {restartButton}
              </AlertDescription>
            </Alert>
          )}
          <SurfaceCard className="space-y-4">
            <KeyValueList
              columns={4}
              items={[
                { label: t('service.version'), value: health?.version ?? '—' },
                {
                  label: t('service.uptime'),
                  value:
                    online && health?.started_at
                      ? duration(now - Date.parse(health.started_at))
                      : '—',
                },
                {
                  label: t('service.activeTasks'),
                  value: online
                    ? t('service.activeTaskCount', {
                        count: value.recent_tasks.filter((task) =>
                          isTaskActive(task.state),
                        ).length,
                      })
                    : '—',
                },
                {
                  label: t('common.dataDirectory'),
                  value: health?.data_dir ?? '—',
                  mono: true,
                  copy: health?.data_dir,
                },
              ]}
            />
            <div className="flex flex-wrap items-center gap-2 border-t border-border pt-4">
              <div className="flex flex-wrap items-center gap-2">
                {online ? (
                  <>
                    {!versionMismatch && restartButton}
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      disabled={!api.native || !!busy}
                      onClick={(event) => {
                        actionButton.current = event.currentTarget
                        void prepare('stop')
                      }}
                    >
                      <Square />
                      {t('service.stop')}
                    </Button>
                  </>
                ) : (
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    disabled={!api.native || !!busy || loading}
                    onClick={() => void control('start')}
                  >
                    <Play />
                    {t('service.start')}
                  </Button>
                )}
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={!api.native || !!busy}
                  onClick={() => {
                    void api
                      .openDataDirectory()
                      .catch((error) =>
                        notify({ tone: 'error', message: errorMessage(error) }),
                      )
                  }}
                >
                  <FolderOpen />
                  {t('service.openDirectory')}
                </Button>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={!api.native || !!busy}
                  onClick={() => {
                    void api.openServiceLog().catch((error) =>
                      notify({
                        tone: 'error',
                        message: () =>
                          t('logs.openApplicationFailed', {
                            error: errorMessage(error),
                          }),
                      }),
                    )
                  }}
                >
                  <FileText />
                  {t('logs.open')}
                </Button>
              </div>
              {busy && (
                <span
                  className="inline-flex items-center gap-1.5 text-xs text-muted-foreground"
                  role="status"
                >
                  <LoaderCircle className="size-3.5 spin" />
                  {t(busy)}
                </span>
              )}
            </div>
          </SurfaceCard>
        </div>
      </Section>
      <ConfirmDialog
        open={!!confirmation}
        title={
          confirmation?.action === 'restart'
            ? t('service.confirmRestart')
            : t('service.confirmStop')
        }
        description={
          active.length
            ? t('service.affectedTasks', { count: active.length })
            : t('service.noActiveTasks')
        }
        confirmLabel={
          confirmation?.action === 'restart'
            ? t('service.restart')
            : t('service.stop')
        }
        busy={!!busy}
        onClose={() => setConfirmation(null)}
        onCloseAutoFocus={() => setRestoreFocus(true)}
        onConfirm={() => {
          if (confirmation) void control(confirmation.action)
        }}
      >
        {!!active.length && (
          <ul className="max-h-44 divide-y divide-border overflow-y-auto rounded-lg border border-border text-xs">
            {active.map((task) => (
              <li key={task.id} className="space-y-1 px-3 py-2">
                <p className="font-medium">
                  {cliNames[task.cli_id]} - {taskStateName(task.state)}
                </p>
                <p className="wrap-anywhere select-text">
                  {task.prompt_preview}
                </p>
                <code className="block wrap-anywhere font-mono text-muted-foreground">
                  {task.id}
                </code>
              </li>
            ))}
          </ul>
        )}
        {active.some((task) => task.cli_id === 'hermes') && (
          <p className="text-xs text-warning">{t('service.verifyHermes')}</p>
        )}
      </ConfirmDialog>
    </div>
  )
}
