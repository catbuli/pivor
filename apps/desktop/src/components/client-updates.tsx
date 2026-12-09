import { ArrowUpRight, LoaderCircle, RefreshCw } from 'lucide-react'
import { useI18n } from '@/i18n'
import { ChangelogDialog } from '@/components/changelog-dialog'
import { Button } from '@/components/ui/button'
import {
  checkClientUpdates,
  hasUpdateNotice,
  openUpdateDialog,
  useClientUpdates,
} from '@/lib/client-updates'

export function ClientUpdates({ version }: { version: string }) {
  const { t } = useI18n()
  const state = useClientUpdates()
  const { checking, downloading, installing, readyVersion, progress } = state
  const busy = checking || downloading || installing
  const entryLabel = readyVersion
    ? t('updates.readyEntry', { version: readyVersion })
    : downloading && progress
      ? t(`updates.stage.${progress.stage}`)
      : t('updates.availableEntry', {
          version: state.result?.latest_version ?? '',
        })

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center justify-center gap-2">
        <span
          className="inline-flex h-7 items-center rounded-md bg-rail px-2.5 text-xs text-muted-foreground tabular-nums select-text"
          aria-label={`${t('updates.desktopVersion')}: ${version}`}
        >
          v{version}
        </span>
        <Button
          type="button"
          size="sm"
          variant="outline"
          disabled={busy}
          onClick={() => void checkClientUpdates()}
        >
          {checking ? <LoaderCircle className="spin" /> : <RefreshCw />}
          {checking ? t('common.checking') : t('updates.check')}
        </Button>
        <ChangelogDialog />
      </div>
      {hasUpdateNotice(state) && (
        <Button
          type="button"
          variant="ghost"
          size="sm"
          className="max-w-full text-info"
          onClick={openUpdateDialog}
        >
          <span
            className="size-1.5 shrink-0 rounded-full bg-danger"
            aria-hidden="true"
          />
          <span className="truncate">{entryLabel}</span>
          <ArrowUpRight />
        </Button>
      )}
    </div>
  )
}
