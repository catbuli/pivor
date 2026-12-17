import { useEffect, useRef, useState } from 'react'
import { api, errorMessage } from '@/api'
import type {
  ServiceStart,
  ServiceStatus,
  TaskActivitySummary,
} from '@/bindings'
import { ConfirmDialog } from '@/components/shared/confirm-dialog'
import { translate, useI18n } from '@/i18n'
import { cliNames } from '@/lib/cli-labels'
import { isTaskActive, taskStateName } from '@/lib/task-labels'
import { useToast } from '@/lib/use-toast'

export function useServiceStartup(onChanged: () => void) {
  const { t } = useI18n()
  const notify = useToast()
  const initialized = useRef(false)
  const [pending, setPending] = useState<{
    status: ServiceStatus
    desktop: string
  } | null>(null)
  const [busy, setBusy] = useState(false)
  const active =
    pending?.status.recent_tasks.filter((task) => isTaskActive(task.state)) ??
    []
  const health = pending?.status.health

  const report = async (result: ServiceStart | null, initial = false) => {
    if (!result) return
    const { health } = result.status
    if (result.kind === 'version_mismatch') {
      setPending({ status: result.status, desktop: await api.desktopVersion() })
      return
    }
    setPending(null)
    if (result.kind === 'reused') {
      notify({
        tone: 'info',
        message: () =>
          translate('service.reused', {
            version: health.version,
            origin: translate(`service.origin.${health.origin ?? 'unknown'}`),
          }),
      })
    } else if (!initial) {
      notify({ tone: 'success', message: () => translate('service.started') })
    }
    if (!initial) onChanged()
  }

  const failed = (error: unknown) => {
    setPending(null)
    notify({ tone: 'error', message: errorMessage(error) })
  }

  useEffect(() => {
    if (!api.native || initialized.current) return
    initialized.current = true
    void api
      .takeServiceStartup()
      .then((result) => report(result, true))
      .catch(failed)
  }, [])

  const start = async (result?: ServiceStart) => {
    try {
      await report(result ?? (await api.controlService('start')))
    } catch (error) {
      failed(error)
    }
  }

  const confirm = async () => {
    if (!health || busy) return
    setBusy(true)
    try {
      const result = await api.controlService('switch', {
        instance_id: health.instance_id,
        active_task_ids: active.map((task) => task.id),
      })
      await report(result)
    } catch (error) {
      failed(error)
      onChanged()
    } finally {
      setBusy(false)
    }
  }

  return {
    start,
    dialog: pending && health && (
      <ConfirmDialog
        open
        title={t('service.confirmSwitch')}
        description={t('service.switchDescription', {
          origin: t(`service.origin.${health.origin ?? 'unknown'}`),
          service: health.version,
          desktop: pending.desktop,
        })}
        confirmLabel={t('service.switch')}
        cancelLabel={t('service.keep')}
        busy={busy}
        busyLabel={t('service.restarting')}
        onClose={() => setPending(null)}
        onCloseAutoFocus={() => {}}
        onConfirm={() => void confirm()}
      >
        <p className="text-xs">
          {active.length
            ? t('service.affectedTasks', { count: active.length })
            : t('service.noActiveTasks')}
        </p>
        <AffectedTasks active={active} />
      </ConfirmDialog>
    ),
  }
}

export function AffectedTasks({
  active,
}: {
  active: Pick<
    TaskActivitySummary,
    'id' | 'kind' | 'cli_id' | 'state' | 'prompt_preview'
  >[]
}) {
  const { t } = useI18n()
  return (
    <>
      {!!active.length && (
        <ul className="max-h-44 divide-y divide-border overflow-y-auto rounded-lg border border-border text-xs">
          {active.map((task) => (
            <li key={task.id} className="space-y-1 px-3 py-2">
              <p className="font-medium">
                {task.kind === 'context_summary'
                  ? t('contextSummary.node', { cli: cliNames[task.cli_id] })
                  : cliNames[task.cli_id]}{' '}
                · {taskStateName(task.state)}
              </p>
              <p className="wrap-anywhere select-text">{task.prompt_preview}</p>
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
    </>
  )
}
