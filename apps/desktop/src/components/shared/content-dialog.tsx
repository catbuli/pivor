import type { ComponentProps, ReactNode } from 'react'
import { X } from 'lucide-react'
import { Dialog } from 'radix-ui'
import { useI18n } from '@/i18n'
import { Button } from '@/components/ui/button'
import { cn } from '@/lib/utils'

export function ContentDialog({
  title,
  description,
  actions,
  closeDisabled,
  className,
  children,
  ...props
}: ComponentProps<typeof Dialog.Content> & {
  title: string
  description?: ReactNode
  actions?: ReactNode
  closeDisabled?: boolean
}) {
  const { t } = useI18n()
  return (
    <Dialog.Portal>
      <Dialog.Overlay className="fixed inset-0 z-40 animate-overlay-in bg-black/40 backdrop-blur-xs" />
      <Dialog.Content
        aria-modal="true"
        {...(!description && { 'aria-describedby': undefined })}
        className={cn(
          'dialog-frame fixed inset-0 z-50 m-auto flex h-fit max-w-xl animate-dialog-in flex-col overflow-hidden rounded-xl border border-border bg-surface text-sm shadow-dialog',
          className,
        )}
        {...props}
      >
        <div className="flex shrink-0 items-start justify-between gap-3 px-5 py-4">
          <div className="min-w-0 flex-1">
            <Dialog.Title className="text-lg font-semibold">
              {title}
            </Dialog.Title>
            {description && (
              <Dialog.Description asChild>
                <div className="mt-1 text-xs text-muted-foreground">
                  {description}
                </div>
              </Dialog.Description>
            )}
          </div>
          <div className="-mt-1 -mr-1.5 flex shrink-0 items-center gap-1">
            {actions}
            <Dialog.Close asChild>
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                disabled={closeDisabled}
                aria-label={t('common.close')}
              >
                <X />
              </Button>
            </Dialog.Close>
          </div>
        </div>
        {children}
      </Dialog.Content>
    </Dialog.Portal>
  )
}
