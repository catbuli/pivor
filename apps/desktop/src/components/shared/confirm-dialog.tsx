import { useI18n } from '@/i18n'
import type { ReactNode } from 'react'
import { AlertDialog } from 'radix-ui'
import { LoaderCircle } from 'lucide-react'
import { Button } from '@/ui/components/button'

export function ConfirmDialog({
  open,
  title,
  description,
  confirmLabel,
  confirmPreset = 'destructive',
  secondaryAction,
  cancelLabel,
  busyLabel,
  busy = false,
  disabled = false,
  children,
  onClose,
  onConfirm,
  onCloseAutoFocus,
}: {
  open: boolean
  title: string
  description: ReactNode
  confirmLabel: string
  confirmPreset?: 'default' | 'destructive'
  secondaryAction?: ReactNode
  cancelLabel?: string
  busyLabel?: string
  busy?: boolean
  disabled?: boolean
  children?: ReactNode
  onClose: () => void
  onConfirm: () => void
  onCloseAutoFocus: () => void
}) {
  const { t } = useI18n()
  return (
    <AlertDialog.Root
      open={open}
      onOpenChange={(next) => {
        if (!next && !busy) onClose()
      }}
    >
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="fixed inset-0 z-50 animate-overlay-in bg-black/40 backdrop-blur-xs" />
        <AlertDialog.Content
          className="fixed inset-0 z-50 m-auto h-fit dialog-frame max-w-md animate-dialog-in space-y-3 overflow-y-auto rounded-xl border border-border bg-surface p-6 text-sm shadow-dialog"
          onEscapeKeyDown={(event) => {
            if (busy) event.preventDefault()
          }}
          onCloseAutoFocus={(event) => {
            event.preventDefault()
            onCloseAutoFocus()
          }}
        >
          <AlertDialog.Title className="text-lg font-semibold">
            {title}
          </AlertDialog.Title>
          <AlertDialog.Description className="text-xs text-muted-foreground tabular-nums">
            {description}
          </AlertDialog.Description>
          {children}
          <div className="flex flex-wrap justify-end gap-2 pt-2">
            <AlertDialog.Cancel asChild>
              <Button type="button" size="sm" preset="outline" disabled={busy}>
                {cancelLabel ?? t('common.back')}
              </Button>
            </AlertDialog.Cancel>
            {secondaryAction}
            <Button
              type="button"
              size="sm"
              preset={confirmPreset}
              disabled={busy || disabled}
              onClick={onConfirm}
            >
              {busy && <LoaderCircle className="spin" />}
              {busy ? (busyLabel ?? t('common.working')) : confirmLabel}
            </Button>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  )
}
