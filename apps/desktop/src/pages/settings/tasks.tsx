import { useI18n } from '@/i18n'
import { ConfirmDialog } from '@/components/shared/confirm-dialog'
import { KeyValueList } from '@/components/shared/key-value-list'
import { Section } from '@/components/shared/section'
import { SettingRow } from '@/components/shared/setting-row'
import { SurfaceCard } from '@/ui/components/surface-card'
import { WorkspaceSettings } from '@/pages/settings/workspaces'
import { useEffect, useRef, useState } from 'react'
import {
  LoaderCircle,
  RefreshCw,
  Trash2,
  Workflow,
  HardDrive,
} from 'lucide-react'
import { api, errorMessage } from '@/api'
import {
  MAX_ACTIVE_TASKS,
  MAX_CONCURRENT_TASKS,
  type HistoryCleanupPreview,
  type Settings,
} from '@/bindings'
import { inactivityDuration } from '@/lib/task-progress'
import { useTaskQuery } from '@/lib/use-task-query'
import { useToast } from '@/lib/use-toast'
import { formatBytes as bytes } from '@/lib/format-bytes'
import { Alert, AlertDescription } from '@/ui/components/alert'
import { Button } from '@/ui/components/button'
import { FieldSet } from '@/ui/components/field'
import { NativeSelect, NativeSelectOption } from '@/ui/components/native-select'
import { Switch } from '@/ui/components/switch'

const activeTaskOptions = [MAX_CONCURRENT_TASKS, 32, 64, 128, MAX_ACTIVE_TASKS]
const retentionOptions = [7, 30, 90, 180, 365]
const inactivityOptions = [
  {
    field: 'task_inactivity_warning_secs',
    title: 'storage.inactivityWarning',
    description: 'storage.inactivityWarningDescription',
    hint: 'storage.inactivityWarningHint',
    seconds: [null, 180, 300, 600, 900, 1800],
  },
  {
    field: 'task_inactivity_timeout_secs',
    title: 'storage.inactivityTimeout',
    description: 'storage.inactivityTimeoutDescription',
    hint: 'storage.inactivityTimeoutHint',
    seconds: [300, 900, 1800, 3600, 7200, null],
  },
] as const

export function TaskSettings({
  settings,
  disabled,
  invalidWorkspace,
  refreshKey,
  onChange,
  onHistoryChanged,
}: {
  settings: Settings
  disabled: boolean
  invalidWorkspace: boolean
  refreshKey: number
  onChange: (patch: Partial<Settings>) => void
  onHistoryChanged: () => void
}) {
  const { locale, t } = useI18n()
  const { value, error, loading, retry } = useTaskQuery(
    api.historyUsage,
    refreshKey,
  )
  const [olderThanDays, setOlderThanDays] = useState(30)
  const previewButton = useRef<HTMLButtonElement>(null)
  const historyTitle = useRef<HTMLHeadingElement>(null)
  const [restoreFocus, setRestoreFocus] = useState(false)
  const [confirmation, setConfirmation] =
    useState<HistoryCleanupPreview | null>(null)
  const [busy, setBusy] = useState<'preview' | 'cleanup' | null>(null)
  const notify = useToast()
  const activeTaskLimit = settings.max_active_tasks
  const activeTaskChoices = activeTaskOptions.includes(activeTaskLimit)
    ? activeTaskOptions
    : [...activeTaskOptions, activeTaskLimit].sort((a, b) => a - b)
  const retentionDays = settings.history_retention_days
  const options =
    retentionDays && !retentionOptions.includes(retentionDays)
      ? [...retentionOptions, retentionDays].sort((a, b) => a - b)
      : retentionOptions

  useEffect(() => {
    if (!restoreFocus || confirmation || busy || loading) return
    const target =
      !disabled && !error && value
        ? previewButton.current
        : historyTitle.current
    target?.focus()
    setRestoreFocus(false)
  }, [restoreFocus, confirmation, busy, loading, disabled, error, value])

  const preview = async () => {
    setBusy('preview')
    try {
      const result = await api.previewHistoryCleanup({
        older_than_days: olderThanDays,
      })
      if (!result.task_count && !result.log_count) {
        notify({
          tone: 'info',
          message: () =>
            t('storage.nothingToRemove') +
            (result.skipped_worktree_sessions
              ? t('storage.skippedWorktreeSessions', {
                  count: result.skipped_worktree_sessions,
                })
              : ''),
        })
      } else {
        setConfirmation(result)
      }
    } catch (error) {
      notify({ tone: 'error', message: errorMessage(error) })
    } finally {
      setBusy(null)
    }
  }

  const cleanup = async () => {
    if (!confirmation) return
    setBusy('cleanup')
    try {
      const result = await api.cleanupHistory({ before: confirmation.before })
      setConfirmation(null)
      notify({
        message: () =>
          [
            t('storage.cleaned', {
              sessions: result.removed_sessions,
              tasks: result.removed_tasks,
              logs: result.removed_logs,
              size: bytes(result.freed_log_bytes),
            }),
            result.skipped_worktree_sessions
              ? t('storage.skippedWorktreeSessions', {
                  count: result.skipped_worktree_sessions,
                })
              : '',
            result.failed_logs
              ? t('storage.failedLogs', { count: result.failed_logs })
              : '',
            result.log_scan_failed ? t('storage.logScanFailed') : '',
            result.removed_tasks && !result.database_compacted
              ? t('storage.compactionIncomplete')
              : '',
          ].join(''),
        tone:
          result.failed_logs ||
          result.log_scan_failed ||
          (result.removed_tasks && !result.database_compacted)
            ? 'warning'
            : 'success',
      })
      retry()
      onHistoryChanged()
    } catch (error) {
      setConfirmation(null)
      notify({ tone: 'error', message: errorMessage(error) })
      retry()
      onHistoryChanged()
    } finally {
      setBusy(null)
    }
  }

  return (
    <div className="space-y-6">
      <Section icon={Workflow} title={t('storage.scheduling')}>
        <SurfaceCard padding="none">
          <SettingRow
            title={t('storage.concurrency')}
            htmlFor="max-concurrent-tasks"
            description={t('storage.concurrencyDescription')}
            hint={t('storage.concurrencyHint')}
          >
            {(descriptionId) => (
              <NativeSelect
                id="max-concurrent-tasks"
                value={settings.max_concurrent_tasks}
                size="sm"
                aria-describedby={descriptionId}
                disabled={disabled}
                onChange={(event) =>
                  onChange({ max_concurrent_tasks: Number(event.target.value) })
                }
              >
                {Array.from(
                  { length: MAX_CONCURRENT_TASKS },
                  (_, index) => index + 1,
                ).map((count) => (
                  <NativeSelectOption key={count} value={count}>
                    {t(
                      count === 1
                        ? 'storage.sequential'
                        : 'storage.concurrencyCount',
                      { count },
                    )}
                  </NativeSelectOption>
                ))}
              </NativeSelect>
            )}
          </SettingRow>
          <SettingRow
            title={t('storage.activeTaskLimit')}
            htmlFor="max-active-tasks"
            description={t('storage.activeTaskLimitDescription')}
            hint={t('storage.activeTaskLimitHint')}
          >
            {(descriptionId) => (
              <NativeSelect
                id="max-active-tasks"
                value={activeTaskLimit}
                size="sm"
                aria-describedby={descriptionId}
                disabled={disabled}
                onChange={(event) =>
                  onChange({ max_active_tasks: Number(event.target.value) })
                }
              >
                {activeTaskChoices.map((count) => (
                  <NativeSelectOption key={count} value={count}>
                    {t('storage.concurrencyCount', { count })}
                  </NativeSelectOption>
                ))}
              </NativeSelect>
            )}
          </SettingRow>
          {inactivityOptions.map(
            ({ field, title, description, hint, seconds }) => {
              const value = settings[field]
              const choices: (number | null)[] = [...seconds]
              if (value != null && !choices.includes(value)) choices.push(value)
              return (
                <SettingRow
                  key={field}
                  title={t(title)}
                  htmlFor={field}
                  description={t(description)}
                  hint={t(hint)}
                  responsive
                >
                  {(descriptionId) => (
                    <NativeSelect
                      id={field}
                      size="sm"
                      className="tabular-nums"
                      aria-describedby={descriptionId}
                      disabled={disabled}
                      value={value ?? ''}
                      onChange={(event) =>
                        onChange({
                          [field]: event.target.value
                            ? Number(event.target.value)
                            : null,
                        })
                      }
                    >
                      {choices.map((choice) => (
                        <NativeSelectOption
                          key={choice ?? 'off'}
                          value={choice ?? ''}
                        >
                          {choice === null
                            ? t('common.off')
                            : inactivityDuration(choice)}
                        </NativeSelectOption>
                      ))}
                    </NativeSelect>
                  )}
                </SettingRow>
              )
            },
          )}
          <SettingRow
            title={t('storage.gitWorktree')}
            htmlFor="default-worktree"
            description={t('storage.worktreeDescription')}
            hint={t('storage.worktreeHint')}
          >
            {(descriptionId) => (
              <Switch
                id="default-worktree"
                checked={settings.default_worktree}
                disabled={disabled}
                aria-describedby={descriptionId}
                onCheckedChange={(default_worktree) =>
                  onChange({ default_worktree })
                }
              />
            )}
          </SettingRow>
          <SettingRow
            title={t('storage.concurrentWrites')}
            htmlFor="concurrent-directory-writes"
            description={t('storage.concurrentWritesDescription')}
            hint={t('storage.concurrentWritesHint')}
          >
            {(descriptionId) => (
              <Switch
                id="concurrent-directory-writes"
                checked={settings.allow_concurrent_directory_writes}
                disabled={disabled}
                aria-describedby={descriptionId}
                onCheckedChange={(allow_concurrent_directory_writes) =>
                  onChange({ allow_concurrent_directory_writes })
                }
              />
            )}
          </SettingRow>
        </SurfaceCard>
      </Section>
      <FieldSet disabled={disabled}>
        <WorkspaceSettings
          restricted={settings.restrict_workspaces}
          invalid={invalidWorkspace}
          workspaces={settings.workspaces}
          onRestrictedChange={(restrict_workspaces) =>
            onChange({ restrict_workspaces })
          }
          onWorkspacesChange={(workspaces) => onChange({ workspaces })}
        />
      </FieldSet>
      <Section
        icon={HardDrive}
        title={t('storage.historyAndLogs')}
        headingRef={historyTitle}
        actions={
          <Button
            size="icon-xs"
            preset="ghost"
            type="button"
            aria-label={t('storage.refresh')}
            title={t('storage.refresh')}
            onClick={retry}
            disabled={disabled || !!busy || loading}
          >
            <RefreshCw className={loading ? 'spin' : ''} />
          </Button>
        }
      >
        <div className="space-y-2">
          {error && (
            <Alert preset="destructive">
              <AlertDescription>
                {t('storage.loadFailed', { error })}{' '}
                <Button size="xs" preset="link" type="button" onClick={retry}>
                  {t('common.retry')}
                </Button>
              </AlertDescription>
            </Alert>
          )}
          <SurfaceCard padding="none">
            <KeyValueList
              className="p-5"
              columns={3}
              aria-label={t('storage.usage')}
              aria-busy={loading}
              items={[
                {
                  label: t('storage.sessionsAndTasks'),
                  value: value
                    ? `${value.session_count.toLocaleString(locale)} / ${value.task_count.toLocaleString(locale)}`
                    : '—',
                },
                {
                  label: t('storage.database'),
                  value: value ? bytes(value.database_bytes) : '—',
                },
                {
                  label: t('storage.logs'),
                  value: value ? bytes(value.log_bytes) : '—',
                },
              ]}
            />
            <SettingRow
              title={t('storage.automaticCleanup')}
              htmlFor="auto-cleanup"
              description={t('storage.automaticCleanupDescription')}
              hint={t('storage.automaticCleanupHint')}
            >
              {(descriptionId) => (
                <Switch
                  id="auto-cleanup"
                  checked={retentionDays !== null}
                  disabled={disabled || !!busy}
                  aria-describedby={descriptionId}
                  onCheckedChange={(enabled) =>
                    onChange({ history_retention_days: enabled ? 30 : null })
                  }
                />
              )}
            </SettingRow>
            {retentionDays !== null && (
              <SettingRow
                title={t('storage.retention')}
                htmlFor="history-retention-days"
              >
                <NativeSelect
                  id="history-retention-days"
                  size="sm"
                  value={retentionDays}
                  disabled={disabled || !!busy}
                  onChange={(event) =>
                    onChange({
                      history_retention_days: Number(event.target.value),
                    })
                  }
                >
                  {options.map((days) => (
                    <NativeSelectOption key={days} value={days}>
                      {t('storage.days', { days })}
                    </NativeSelectOption>
                  ))}
                </NativeSelect>
              </SettingRow>
            )}
            <SettingRow
              title={t('storage.cleanupRange')}
              htmlFor="cleanup-range"
              description={t('storage.cleanupDescription')}
              hint={t('storage.cleanupHint')}
              responsive="wide"
            >
              {(descriptionId) => (
                <>
                  <div className="w-44 max-w-full">
                    <NativeSelect
                      id="cleanup-range"
                      size="sm"
                      value={olderThanDays}
                      disabled={disabled || !!busy || !!error}
                      aria-describedby={descriptionId}
                      onChange={(event) =>
                        setOlderThanDays(Number(event.target.value))
                      }
                    >
                      {retentionOptions.map((days) => (
                        <NativeSelectOption key={days} value={days}>
                          {t('storage.finishedBefore', { days })}
                        </NativeSelectOption>
                      ))}
                      <NativeSelectOption value={0}>
                        {t('storage.allFinishedSessions')}
                      </NativeSelectOption>
                    </NativeSelect>
                  </div>
                  <Button
                    ref={previewButton}
                    size="sm"
                    preset="outline"
                    type="button"
                    disabled={disabled || !!busy || !!error || !value}
                    onClick={() => void preview()}
                  >
                    {busy ? <LoaderCircle className="spin" /> : <Trash2 />}
                    {busy === 'preview'
                      ? t('storage.previewing')
                      : busy === 'cleanup'
                        ? t('storage.cleaning')
                        : t('storage.preview')}
                  </Button>
                </>
              )}
            </SettingRow>
          </SurfaceCard>
        </div>
      </Section>
      <ConfirmDialog
        open={!!confirmation}
        title={t('storage.confirmTitle')}
        description={
          t('storage.confirmDescription', {
            sessions: confirmation?.session_count ?? 0,
            tasks: confirmation?.task_count ?? 0,
            logs: confirmation?.log_count ?? 0,
            size: bytes(confirmation?.log_bytes ?? 0),
          }) +
          (confirmation?.skipped_worktree_sessions
            ? t('storage.skippedWorktreeSessions', {
                count: confirmation.skipped_worktree_sessions,
              })
            : '')
        }
        busy={!!busy}
        disabled={disabled}
        confirmLabel={t('storage.confirm')}
        busyLabel={t('storage.cleaning')}
        onClose={() => setConfirmation(null)}
        onCloseAutoFocus={() => setRestoreFocus(true)}
        onConfirm={() => void cleanup()}
      />
    </div>
  )
}
