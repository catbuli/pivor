import { useI18n } from '@/i18n'
import { useEffect, useState } from 'react'
import { Check, Copy, X } from 'lucide-react'
import { Button } from '@/components/ui/button'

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
  const message =
    status === 'copied'
      ? t('copy.copiedItem', { label })
      : status === 'failed'
        ? t('copy.manual')
        : t('copy.item', { label })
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
        variant="ghost"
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
        <Icon />
        {variant === 'text' &&
          (status === 'idle'
            ? t('copy.item', { label })
            : status === 'copied'
              ? t('copy.copied')
              : t('copy.failed'))}
      </Button>
      <span className="sr-only" role="status">
        {status === 'idle' ? '' : message}
      </span>
    </>
  )
}
