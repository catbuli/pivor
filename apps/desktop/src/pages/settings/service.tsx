import { useI18n, type MessageKey } from '@/i18n'
import { StatusBadge } from '@/ui/components/status-badge'
import { ConfirmDialog } from '@/components/shared/confirm-dialog'
import { KeyValueList } from '@/components/shared/key-value-list'
import { ElapsedTime } from '@/components/shared/elapsed-time'
import { Section } from '@/components/shared/section'
import { SurfaceCard } from '@/ui/components/surface-card'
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
import type { ServiceStart, TaskRecord } from '@/bindings'
import { AffectedTasks } from '@/components/service-startup'
import { useTaskQuery } from '@/lib/use-task-query'
import { useToast } from '@/lib/use-toast'
import { Button } from '@/ui/components/button'
import { Alert, AlertDescription, AlertTitle } from '@/ui/components/alert'

type Confirmation = {
  action: 'stop' | 'restart'
  instanceId: string
  active: TaskRecord[]
}

export function ServiceSettings({
  refreshKey,
  onChanged,
  onStart,
}: {
  refreshKey: number
  onChanged: () => void
  onStart: (result?: ServiceStart) => Promise<void>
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
  const managed = health?.origin === 'desktop'
  const desktopVersion = desktop.value
  const versionMismatch =
    online && health && desktopVersion && health.version !== desktopVersion
  const active = confirmation?.active ?? []

  const prepare = async (action: 'stop' | 'restart') => {
    setBusy('service.checkingTasks')
    try {
      const [status, active] = await Promise.all([
        api.serviceStatus(),
        api.tasks(),
      ])
      setConfirmation({ action, instanceId: status.health.instance_id, active })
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
      if (action === 'start') {
        await onStart()
        retry()
        return
      }
      const result = await api.controlService(
        action,
        confirmation
          ? {
              instance_id: confirmation.instanceId,
              active_task_ids: active.map((task) => task.id),
            }
          : undefined,
      )
      setConfirmation(null)
      if (result && result.kind !== 'started') {
        await onStart(result)
        retry()
        return
      }
      notify({
        tone: 'success',
        message: () =>
          action === 'stop' ? t('service.stopped') : t('service.restarted'),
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
      preset="outline"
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
        hint={online && managed && t('service.desktopManagedHint')}
        headingRef={title}
        actions={
          <StatusBadge
            tone={
              loading
                ? 'muted'
                : versionMismatch
                  ? 'warning'
                  : online
                    ? 'success'
                    : 'danger'
            }
          >
            {loading
              ? t('service.loading')
              : versionMismatch
                ? t('service.switchPending')
                : online
                  ? t('service.connected')
                  : t('service.disconnected')}
          </StatusBadge>
        }
      >
        <div className="space-y-2">
          {error && (
            <Alert preset="destructive">
              <AlertDescription>
                {error}{' '}
                <Button size="xs" preset="link" type="button" onClick={retry}>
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
                <Button
                  type="button"
                  size="sm"
                  preset="outline"
                  disabled={!api.native || !!busy}
                  onClick={() => void control('start')}
                >
                  {t('service.reviewSwitch')}
                </Button>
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
                    online && health?.started_at ? (
                      <ElapsedTime since={health.started_at} />
                    ) : (
                      '—'
                    ),
                },
                {
                  label: t('service.activeTasks'),
                  value: online
                    ? t('service.activeTaskCount', {
                        count: value.health.active_tasks,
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
            {online && (
              <p className="text-xs text-muted-foreground">
                {t(
                  managed
                    ? 'service.desktopManaged'
                    : health?.origin === 'cli'
                      ? 'service.cliManaged'
                      : 'service.unknownOrigin',
                )}
              </p>
            )}
            <div className="flex flex-wrap items-center gap-2 border-t border-border pt-4">
              <div className="flex flex-wrap items-center gap-2">
                {online && managed && !versionMismatch ? (
                  <>
                    {restartButton}
                    <Button
                      type="button"
                      size="sm"
                      preset="outline"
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
                ) : !online ? (
                  <Button
                    type="button"
                    size="sm"
                    preset="outline"
                    disabled={!api.native || !!busy || loading}
                    onClick={() => void control('start')}
                  >
                    <Play />
                    {t('service.start')}
                  </Button>
                ) : null}
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  type="button"
                  size="sm"
                  preset="outline"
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
                  preset="outline"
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
        <AffectedTasks
          active={active.map((task) => ({
            ...task,
            prompt_preview: Array.from(task.prompt).slice(0, 120).join(''),
          }))}
        />
      </ConfirmDialog>
    </div>
  )
}
