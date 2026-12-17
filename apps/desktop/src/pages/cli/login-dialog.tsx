import { ContentDialog } from '@/components/shared/content-dialog'
import { useI18n } from '@/i18n'
import { cn } from '@/lib/utils'
import { Button } from '@/ui/components/button'
import { CircleAlert, CircleCheck, Clock, LoaderCircle } from 'lucide-react'
import { Dialog } from 'radix-ui'
import type { ReactNode } from 'react'
import type { CliLoginAttempt } from './use-cli-login'

export function LoginDialog({
  account,
  attempt,
  open,
  selection,
  closeDisabled,
  retryDisabled,
  onClose,
  onRetry,
  onCloseAutoFocus,
}: {
  account: string
  attempt?: CliLoginAttempt
  open: boolean
  selection?: { title: string; description: string; actions: ReactNode }
  closeDisabled?: boolean
  retryDisabled: boolean
  onClose: () => void
  onRetry: () => void
  onCloseAutoFocus: (event: Event) => void
}) {
  const { t } = useI18n()
  const status = attempt?.status ?? 'pending'
  const outcome = {
    pending: {
      icon: LoaderCircle,
      tone: 'text-info',
      title: 'cliLogin.authorizing',
    },
    success: {
      icon: CircleCheck,
      tone: 'text-success',
      title: 'cliLogin.succeeded',
    },
    error: {
      icon: CircleAlert,
      tone: 'text-danger',
      title: 'cliLogin.failedTitle',
    },
    timeout: { icon: Clock, tone: 'text-warning', title: 'cliLogin.timedOut' },
  } as const
  const { icon: Icon, tone, title } = outcome[status]

  return (
    <Dialog.Root open={open} onOpenChange={(next) => !next && onClose()}>
      <ContentDialog
        title={selection?.title ?? t('cliLogin.dialogTitle', { account })}
        description={selection?.description}
        hint={!selection && status === 'pending' && t('cliLogin.timeoutHint')}
        closeDisabled={closeDisabled}
        className="max-w-sm"
        onCloseAutoFocus={onCloseAutoFocus}
      >
        {selection ? (
          <div className="grid gap-2 px-5 pb-5">{selection.actions}</div>
        ) : (
          <>
            <div className="flex items-start gap-3 px-5 pb-5" role="status">
              <Icon
                aria-hidden="true"
                className={cn(
                  'mt-0.5 size-5 shrink-0',
                  tone,
                  status === 'pending' && 'spin',
                )}
              />
              <div className="min-w-0">
                <p className="font-medium">{t(title)}</p>
                <p className="mt-1 text-xs leading-relaxed text-muted-foreground select-text">
                  {attempt && attempt.status !== 'pending'
                    ? attempt.message()
                    : t('cliLogin.wait')}
                </p>
              </div>
            </div>
            <div className="flex justify-end gap-2 border-t border-border px-5 py-3">
              <Dialog.Close asChild>
                <Button
                  type="button"
                  size="sm"
                  preset={status === 'success' ? 'default' : 'outline'}
                >
                  {t(
                    status === 'pending'
                      ? 'cliLogin.viewLater'
                      : 'common.close',
                  )}
                </Button>
              </Dialog.Close>
              {(status === 'error' || status === 'timeout') && (
                <Button
                  type="button"
                  size="sm"
                  disabled={retryDisabled}
                  onClick={onRetry}
                >
                  {t('common.retry')}
                </Button>
              )}
            </div>
          </>
        )}
      </ContentDialog>
    </Dialog.Root>
  )
}
