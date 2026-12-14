import { useI18n } from '@/i18n'
import { Alert, AlertDescription, AlertTitle } from '@/ui/components/alert'
import { Button } from '@/ui/components/button'

export function HistoryFeedback({
  loading,
  error,
  label,
  onRetry,
}: {
  loading: boolean
  error: string
  label: string
  onRetry: () => void
}) {
  const { t } = useI18n()
  if (error) {
    return (
      <Alert
        preset="destructive"
        className="flex items-start justify-between gap-2"
      >
        <div className="min-w-0 wrap-anywhere">
          <AlertTitle>{t('history.loadFailed', { label })}</AlertTitle>
          <AlertDescription>{error}</AlertDescription>
        </div>
        <Button
          type="button"
          preset="outline"
          size="xs"
          onClick={onRetry}
          disabled={loading}
        >
          {t('common.retry')}
        </Button>
      </Alert>
    )
  }

  return loading ? (
    <p className="text-xs text-muted-foreground" role="status">
      {t('history.loading', { label })}
    </p>
  ) : null
}
