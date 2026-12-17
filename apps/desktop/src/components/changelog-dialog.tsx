import { useCallback, useEffect, useRef, useState } from 'react'
import { Dialog } from 'radix-ui'
import { FileText, LoaderCircle } from 'lucide-react'
import { api, errorMessage } from '@/api'
import { formatLocalChangelog } from '@/lib/changelog'
import { useI18n } from '@/i18n'
import { ContentDialog } from '@/components/shared/content-dialog'
import { Button } from '@/ui/components/button'
import { ReleaseNotes } from '@/components/shared/release-notes'

export function ChangelogDialog({
  open,
  onOpenChange,
  onCloseAutoFocus,
  showTrigger = true,
}: {
  open?: boolean
  onOpenChange?: (open: boolean) => void
  onCloseAutoFocus?: () => void
  showTrigger?: boolean
}) {
  const { t } = useI18n()
  const [internalOpen, setInternalOpen] = useState(false)
  const [content, setContent] = useState<string | null>(null)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState('')
  const pending = useRef(false)
  const isOpen = open ?? internalOpen
  const load = useCallback(async () => {
    if (pending.current || content !== null) return
    pending.current = true
    setLoading(true)
    setError('')
    try {
      setContent(formatLocalChangelog(await api.localChangelog()))
    } catch (error) {
      setError(errorMessage(error))
    } finally {
      pending.current = false
      setLoading(false)
    }
  }, [content])
  useEffect(() => {
    if (isOpen) void load()
  }, [isOpen, load])
  return (
    <Dialog.Root
      open={isOpen}
      onOpenChange={(open) => {
        setInternalOpen(open)
        onOpenChange?.(open)
      }}
    >
      {showTrigger && (
        <Dialog.Trigger asChild>
          <Button preset="outline" size="sm">
            <FileText />
            {t('about.releaseNotes')}
          </Button>
        </Dialog.Trigger>
      )}
      <ContentDialog
        title={t('about.releaseNotes')}
        description={t('updates.localChangelogHint')}
        className="max-w-2xl"
        onCloseAutoFocus={(event) => {
          if (!onCloseAutoFocus) return
          event.preventDefault()
          onCloseAutoFocus()
        }}
      >
        <div className="min-h-0 overflow-y-auto border-t border-border p-5">
          {loading && (
            <p
              role="status"
              className="flex items-center gap-2 text-sm text-muted-foreground"
            >
              <LoaderCircle className="size-4 spin" />
              {t('common.loading')}
            </p>
          )}
          {error && (
            <div role="alert" className="space-y-2">
              <p className="wrap-anywhere select-text text-sm text-destructive">
                {error}
              </p>
              {content === null && (
                <Button preset="outline" size="sm" onClick={() => void load()}>
                  {t('common.retry')}
                </Button>
              )}
            </div>
          )}
          {content !== null && (
            <ReleaseNotes
              content={content}
              onOpenUrl={api.openExternalUrl}
              onLinkError={(error) => setError(errorMessage(error))}
            />
          )}
        </div>
      </ContentDialog>
    </Dialog.Root>
  )
}
