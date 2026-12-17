import { useI18n } from '@/i18n'
import { useEffect, useState } from 'react'
import { Check, Copy, X } from 'lucide-react'
import { Button } from '@/ui/components/button'

export function CopyButton({
  text,
  label,
  variant = 'icon',
  disabled = false,
}: {
  text: string
  label: string
  variant?: 'icon' | 'text'
  disabled?: boolean
}) {
  const { t } = useI18n()
  const [feedback, setFeedback] = useState<{ copied: boolean } | null>(null)
  const status = feedback ? (feedback.copied ? 'copied' : 'failed') : 'idle'
  const copyLabel = t('copy.item', { label })
  const message =
    status === 'copied'
      ? t('copy.copiedItem', { label })
      : status === 'failed'
        ? t('copy.manual')
        : copyLabel
  const Icon = status === 'copied' ? Check : status === 'failed' ? X : Copy

  useEffect(() => {
    if (!feedback) return
    const timer = window.setTimeout(() => setFeedback(null), 3000)
    return () => window.clearTimeout(timer)
  }, [feedback])

  return (
    <>
      <Button
        type="button"
        preset="ghost"
        size={variant === 'icon' ? 'icon-xs' : 'xs'}
        disabled={disabled || !text}
        aria-label={message}
        title={message}
        onClick={async () => {
          try {
            await navigator.clipboard.writeText(text)
            setFeedback({ copied: true })
          } catch {
            setFeedback({ copied: false })
          }
        }}
      >
        <Icon
          key={status}
          aria-hidden="true"
          className={status === 'idle' ? undefined : 'animate-feedback-pop'}
        />
        {variant === 'text' && (
          <span aria-hidden="true" className="grid">
            {Object.entries({
              idle: copyLabel,
              copied: t('copy.copied'),
              failed: t('copy.failed'),
            }).map(([state, textLabel]) => (
              <span
                key={state}
                className="invisible col-start-1 row-start-1 data-[visible=true]:visible"
                data-visible={status === state}
              >
                {textLabel}
              </span>
            ))}
          </span>
        )}
      </Button>
      <span className="sr-only" role="status">
        {status === 'idle' ? '' : message}
      </span>
    </>
  )
}
