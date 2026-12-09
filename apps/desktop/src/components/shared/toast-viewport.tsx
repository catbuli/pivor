import { useI18n } from '@/i18n'
import { useEffect, useRef, useState } from 'react'
import { CircleAlert, CircleCheck, Info, TriangleAlert, X } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { cn } from '@/lib/utils'
import { useToastState, type Toast } from '@/lib/use-toast'
import { useAnimatedPresence } from '@/lib/use-animated-presence'

const tones = {
  error: { label: 'toast.error', color: 'text-danger', icon: CircleAlert },
  warning: {
    label: 'toast.warning',
    color: 'text-warning',
    icon: TriangleAlert,
  },
  success: { label: 'toast.success', color: 'text-success', icon: CircleCheck },
  info: { label: 'toast.info', color: 'text-info', icon: Info },
} as const

function ToastCard({
  toast,
  dismiss,
  remove,
}: {
  toast: Toast
  dismiss: (id: number) => void
  remove: (id: number) => void
}) {
  const { t } = useI18n()
  const { label, color, icon: Icon } = tones[toast.tone]
  const urgent = toast.tone === 'error' || toast.tone === 'warning'
  const [hovered, setHovered] = useState(false)
  const [focused, setFocused] = useState(false)
  const remaining = useRef(urgent ? 8000 : 4000)
  const paused = hovered || focused
  const presence = useAnimatedPresence(!toast.closing, () => remove(toast.id))

  useEffect(() => {
    if (paused || toast.closing) return
    const started = performance.now()
    const timer = window.setTimeout(() => dismiss(toast.id), remaining.current)
    return () => {
      window.clearTimeout(timer)
      remaining.current = Math.max(
        0,
        remaining.current - (performance.now() - started),
      )
    }
  }, [dismiss, paused, toast.id, toast.closing])

  return (
    <div
      {...presence.props}
      className="pointer-events-auto flex animate-toast-in items-start gap-2.5 rounded-xl border border-border bg-surface/95 px-3.5 py-3 shadow-floating backdrop-blur-md"
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
      onFocus={() => setFocused(true)}
      onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget))
          setFocused(false)
      }}
    >
      <Icon
        className={cn('mt-0.5 size-4 shrink-0', color)}
        aria-hidden="true"
      />
      <div className="min-w-0 flex-1">
        <div role={urgent ? 'alert' : 'status'}>
          <div className="flex flex-wrap items-baseline gap-x-2 text-xs">
            <span className={cn('font-semibold', color)}>{t(label)}</span>
            {toast.target && (
              <span className="wrap-anywhere text-muted-foreground">
                {toast.target}
              </span>
            )}
            {toast.count > 1 && (
              <span className="text-muted-foreground tabular-nums">
                {t('toast.repeated', { count: toast.count })}
              </span>
            )}
          </div>
          <p className="mt-0.5 max-h-20 overflow-y-auto wrap-anywhere select-text">
            {typeof toast.message === 'string'
              ? toast.message
              : toast.message()}
          </p>
        </div>
        {toast.action && (
          <Button
            type="button"
            variant="link"
            size="xs"
            className="mt-1 px-0"
            onClick={() => {
              toast.action?.run()
              dismiss(toast.id)
            }}
          >
            {t(toast.action.label)}
          </Button>
        )}
      </div>
      <Button
        type="button"
        variant="ghost"
        size="icon-xs"
        aria-label={t('toast.dismiss')}
        onClick={() => dismiss(toast.id)}
      >
        <X />
      </Button>
    </div>
  )
}

export function ToastViewport() {
  const { toasts, dismiss, remove } = useToastState()
  return (
    <div
      aria-live="polite"
      className="pointer-events-none absolute inset-x-4 bottom-full z-60 mb-4 ml-auto flex max-w-96 flex-col gap-2"
    >
      {toasts.map((toast) => (
        <ToastCard
          key={toast.id}
          toast={toast}
          dismiss={dismiss}
          remove={remove}
        />
      ))}
    </div>
  )
}
