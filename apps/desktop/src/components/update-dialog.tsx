import { useEffect, useRef, useState } from 'react'
import { Dialog } from 'radix-ui'
import {
  ArrowRight,
  CircleCheck,
  Download,
  LoaderCircle,
  RotateCw,
} from 'lucide-react'
import { api, errorMessage } from '@/api'
import { useI18n, type Locale } from '@/i18n'
import { ChangelogDialog } from '@/components/changelog-dialog'
import { AffectedTasks } from '@/components/service-startup'
import { ReleaseNotes } from '@/components/shared/release-notes'
import { ConfirmDialog } from '@/components/shared/confirm-dialog'
import { ContentDialog } from '@/components/shared/content-dialog'
import { Button } from '@/ui/components/button'
import { useToast } from '@/lib/use-toast'
import {
  acceptManualDownload,
  closeUpdateDialog,
  completeClientUpdate,
  confirmClientUpdateInstall,
  dismissUpdateConfirmation,
  downloadClientUpdate,
  prepareClientUpdateInstall,
  skipClientUpdate,
  takeUpdateNotices,
  useClientUpdates,
} from '@/lib/client-updates'

export function UpdateDialog({
  dirty,
  saving,
  onChangelogCloseAutoFocus,
}: {
  dirty: boolean
  saving: boolean
  onChangelogCloseAutoFocus: () => void
}) {
  const { locale, t } = useI18n()
  const notify = useToast()
  const {
    result,
    dialogOpen,
    checking,
    downloading,
    preparingInstall,
    installing,
    readyVersion,
    progress,
    confirmation,
    notices,
  } = useClientUpdates()
  const [changelogOpen, setChangelogOpen] = useState(false)
  const restartButton = useRef<HTMLButtonElement>(null)
  const laterButton = useRef<HTMLButtonElement>(null)
  const returnFocus = useRef<HTMLElement | null>(null)
  const settings = useRef({ dirty, saving })
  settings.current = { dirty, saving }
  const readSettings = () => settings.current
  const warnUnsaved = dirty && !saving
  const activeTasks = confirmation?.service?.active_tasks ?? []
  const hasActiveTasks = activeTasks.length > 0
  const busy = downloading || preparingInstall || installing
  const ready = !!readyVersion
  const canDownload = api.native && result?.updater_available
  const manualUrl = result?.download_url ?? result?.release_url
  const phase = preparingInstall
    ? t('service.checkingTasks')
    : progress
      ? t(`updates.stage.${progress.stage}`)
      : ''
  const total = progress?.total_bytes
  const downloaded = progress?.downloaded_bytes ?? 0
  const percent =
    total && total > 0
      ? Math.min(100, Math.floor((downloaded / total) * 100))
      : undefined
  const byteProgress = total
    ? `${formatBytes(downloaded, locale)} / ${formatBytes(total, locale)}`
    : formatBytes(downloaded, locale)
  const reportError = (error: unknown) =>
    notify({ tone: 'error', message: errorMessage(error) })

  useEffect(() => {
    let active = true
    void api
      .desktopVersion()
      .then((version) => {
        if (active) completeClientUpdate(version)
      })
      .catch(() => {})
    return () => {
      active = false
    }
  }, [])

  useEffect(() => {
    for (const notice of takeUpdateNotices()) {
      if (notice.kind === 'error')
        notify({ tone: 'error', message: errorMessage(notice.error) })
      else if (notice.kind === 'updated')
        notify({
          tone: 'success',
          message: t('updates.completed', { version: notice.version }),
          action: {
            label: 'updates.viewChangelog',
            run: () => setChangelogOpen(true),
          },
        })
      else if (notice.kind === 'current')
        notify({
          tone: 'info',
          message: t('updates.upToDate', { version: notice.version }),
        })
      else
        notify({
          tone: 'info',
          message: t(
            api.native ? 'updates.unconfigured' : 'updates.previewOnly',
          ),
        })
    }
  }, [notices, notify, t])

  const manualDownload = async () => {
    if (!manualUrl) return
    acceptManualDownload()
    try {
      await api.openExternalUrl(manualUrl)
    } catch (error) {
      reportError(error)
    }
  }

  return (
    <>
      <Dialog.Root
        open={dialogOpen}
        onOpenChange={(open) => {
          if (!open) closeUpdateDialog()
        }}
      >
        <ContentDialog
          title={ready ? t('updates.ready') : t('updates.available')}
          closeDisabled={preparingInstall || installing}
          description={
            <div className="flex flex-wrap items-center gap-x-1.5 gap-y-0.5 tabular-nums">
              <span className="select-text">v{result?.current_version}</span>
              <ArrowRight className="size-3" aria-hidden="true" />
              <span className="font-medium text-foreground select-text">
                v{readyVersion ?? result?.latest_version}
              </span>
              {result?.published_at && (
                <>
                  <span aria-hidden="true">·</span>
                  <time dateTime={result.published_at}>
                    {t('updates.publishedAt', {
                      date: formatPublishedAt(result.published_at, locale),
                    })}
                  </time>
                </>
              )}
            </div>
          }
          onEscapeKeyDown={(event) => {
            if (preparingInstall || installing || confirmation)
              event.preventDefault()
          }}
          onInteractOutside={(event) => event.preventDefault()}
          onOpenAutoFocus={(event) => {
            returnFocus.current =
              document.activeElement instanceof HTMLElement
                ? document.activeElement
                : null
            event.preventDefault()
            laterButton.current?.focus()
          }}
          onCloseAutoFocus={(event) => {
            event.preventDefault()
            if (returnFocus.current?.isConnected) returnFocus.current.focus()
          }}
        >
          <div className="min-h-0 overflow-y-auto border-y border-border p-5">
            {result?.notes?.trim() ? (
              <ReleaseNotes
                content={result.notes}
                onOpenUrl={api.openExternalUrl}
                onLinkError={reportError}
              />
            ) : (
              <p className="text-sm text-muted-foreground">
                {t('updates.noNotes')}
              </p>
            )}
          </div>
          <div className="flex shrink-0 flex-wrap items-center justify-between gap-3 bg-rail/40 px-5 py-3.5">
            <div className="min-w-0 flex-1">
              {busy ? (
                <div className="space-y-1.5">
                  <div
                    role="status"
                    aria-live="polite"
                    className="flex items-center justify-between gap-2 text-xs"
                  >
                    <span className="flex min-w-0 items-center gap-1.5 truncate">
                      <LoaderCircle className="size-3.5 shrink-0 spin" />
                      <span className="truncate">{phase}</span>
                    </span>
                    {downloading && (
                      <span className="shrink-0 text-muted-foreground tabular-nums">
                        {percent !== undefined
                          ? `${percent}% · ${byteProgress}`
                          : byteProgress}
                      </span>
                    )}
                  </div>
                  {downloading && (
                    <div
                      role="progressbar"
                      aria-label={phase}
                      aria-valuemin={0}
                      aria-valuemax={100}
                      aria-valuenow={percent}
                      aria-valuetext={byteProgress}
                      className="h-1.5 overflow-hidden rounded-full bg-border"
                    >
                      <div
                        className={`h-full rounded-full bg-primary ${percent === undefined ? 'animate-pulse motion-reduce:animate-none' : ''}`}
                        style={{
                          width: percent === undefined ? '28%' : `${percent}%`,
                        }}
                      />
                    </div>
                  )}
                </div>
              ) : ready && saving ? (
                <p role="status" className="text-xs text-muted-foreground">
                  {t('updates.settingsSaving')}
                </p>
              ) : ready ? (
                <p className="flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground">
                  <CircleCheck className="size-3.5 shrink-0 text-success" />
                  <span className="truncate">{t('updates.readyHint')}</span>
                </p>
              ) : !canDownload ? (
                <p className="truncate text-xs text-muted-foreground">
                  {t(
                    manualUrl
                      ? 'updates.manualHint'
                      : 'updates.availableNoInstaller',
                  )}
                </p>
              ) : (
                <Button
                  type="button"
                  preset="ghost"
                  size="sm"
                  className="-ml-2 text-muted-foreground"
                  onClick={skipClientUpdate}
                >
                  {t('updates.skip')}
                </Button>
              )}
            </div>
            <div className="flex max-w-full flex-wrap items-center justify-end gap-2">
              {!installing && (
                <Button
                  ref={laterButton}
                  type="button"
                  preset="outline"
                  size="sm"
                  disabled={preparingInstall}
                  onClick={closeUpdateDialog}
                >
                  {t(
                    ready
                      ? 'updates.restartLater'
                      : downloading
                        ? 'updates.downloadInBackground'
                        : 'updates.later',
                  )}
                </Button>
              )}
              {ready && !installing ? (
                <Button
                  ref={restartButton}
                  type="button"
                  size="sm"
                  disabled={preparingInstall || saving}
                  onClick={() => void prepareClientUpdateInstall(readSettings)}
                >
                  <RotateCw />
                  {t('updates.restartNow')}
                </Button>
              ) : (
                !busy && (
                  <Button
                    type="button"
                    size="sm"
                    disabled={checking || (!canDownload && !manualUrl)}
                    onClick={() => {
                      if (canDownload) void downloadClientUpdate()
                      else void manualDownload()
                    }}
                  >
                    <Download />
                    {t(
                      canDownload
                        ? 'updates.downloadUpdate'
                        : 'updates.manualDownload',
                    )}
                  </Button>
                )
              )}
            </div>
          </div>
        </ContentDialog>
      </Dialog.Root>
      <ConfirmDialog
        open={!!confirmation}
        title={t(
          hasActiveTasks
            ? 'updates.activeTasksTitle'
            : 'updates.confirmRestart',
        )}
        description={
          <>
            {hasActiveTasks &&
              t('updates.activeTasksDescription', {
                count: activeTasks.length,
              })}
            {warnUnsaved && (
              <span className="block text-warning">
                {t('updates.unsavedSettings')}
              </span>
            )}
          </>
        }
        confirmLabel={t(
          hasActiveTasks ? 'updates.stopAndInstall' : 'updates.restartNow',
        )}
        cancelLabel={t(warnUnsaved ? 'updates.backToSave' : 'common.cancel')}
        disabled={saving}
        busy={installing}
        busyLabel={phase}
        onClose={() => {
          dismissUpdateConfirmation()
          if (warnUnsaved) closeUpdateDialog()
        }}
        onConfirm={() => void confirmClientUpdateInstall(readSettings)}
        onCloseAutoFocus={() => {
          if (dialogOpen)
            (saving ? laterButton : restartButton).current?.focus()
        }}
      >
        {saving && (
          <p role="status" className="text-xs text-muted-foreground">
            {t('updates.settingsSaving')}
          </p>
        )}
        <AffectedTasks active={activeTasks} />
      </ConfirmDialog>
      <ChangelogDialog
        open={changelogOpen}
        onOpenChange={setChangelogOpen}
        onCloseAutoFocus={onChangelogCloseAutoFocus}
        showTrigger={false}
      />
    </>
  )
}

function formatPublishedAt(value: string, locale: Locale) {
  const timestamp = Date.parse(value)
  return Number.isFinite(timestamp)
    ? new Intl.DateTimeFormat(locale, { dateStyle: 'medium' }).format(timestamp)
    : value
}

function formatBytes(value: number, locale: Locale) {
  return `${new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }).format(value / (1024 * 1024))} MB`
}
