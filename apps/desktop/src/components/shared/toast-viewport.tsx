import { useI18n } from '@/i18n'
import { Component, createRef, useEffect, useRef, useState } from 'react'
import { CircleAlert, CircleCheck, Info, TriangleAlert, X } from 'lucide-react'
import { Button } from '@/ui/components/button'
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
      className={cn(
        'flex animate-toast-in items-start gap-2.5 rounded-xl border border-[var(--hairline-strong,var(--line))] bg-[var(--surface-raised,var(--surface))] px-3.5 py-3 shadow-floating',
        !toast.closing && 'pointer-events-auto',
      )}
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
            preset="link"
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
        preset="ghost"
        size="icon-xs"
        aria-label={t('toast.dismiss')}
        onClick={() => dismiss(toast.id)}
      >
        <X />
      </Button>
    </div>
  )
}

type ToastStackProps = Pick<
  ReturnType<typeof useToastState>,
  'toasts' | 'dismiss' | 'remove'
>
type ToastPositions = Map<Element, number>

class ToastStack extends Component<
  ToastStackProps,
  object,
  ToastPositions | null
> {
  private readonly stack = createRef<HTMLDivElement>()
  private readonly animations = new Map<Element, Animation>()
  private reducedMotion?: MediaQueryList

  componentDidMount() {
    this.reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)')
    this.reducedMotion.addEventListener('change', this.cancelMovements)
  }

  getSnapshotBeforeUpdate(previous: ToastStackProps): ToastPositions | null {
    const stack = this.stack.current
    if (!stack || this.reducedMotion?.matches) return null
    const { toasts } = this.props
    if (
      toasts.length === previous.toasts.length &&
      toasts.every(({ id }, index) => id === previous.toasts[index].id)
    )
      return null

    const { bottom } = stack.getBoundingClientRect()
    return new Map(
      Array.from(stack.children, (item) => [
        item,
        item.getBoundingClientRect().top - bottom,
      ]),
    )
  }

  componentDidUpdate(
    _previous: ToastStackProps,
    _state: object,
    positions: ToastPositions | null,
  ) {
    const stack = this.stack.current
    if (!stack || !positions) return
    this.cancelMovements()
    if (this.reducedMotion?.matches) return

    const { bottom } = stack.getBoundingClientRect()
    const movements = Array.from(stack.children, (item) => {
      const from = positions.get(item)
      const delta =
        from === undefined
          ? 0
          : from - (item.getBoundingClientRect().top - bottom)
      return { item, delta }
    })
    const styles = getComputedStyle(stack)
    const duration = styles.getPropertyValue('--motion-duration-snappy').trim()
    const milliseconds =
      parseFloat(duration) * (duration.endsWith('ms') ? 1 : 1000)
    const easing = styles.getPropertyValue('--motion-ease-settle').trim()
    for (const { item, delta } of movements) {
      if (Math.abs(delta) < 0.5) continue
      const movement = item.animate(
        [
          { transform: `translateY(${delta}px)` },
          { transform: 'translateY(0)' },
        ],
        {
          duration:
            Number.isFinite(milliseconds) && milliseconds >= 0
              ? milliseconds
              : 200,
          easing: easing || 'cubic-bezier(0.2, 0.9, 0.3, 1)',
        },
      )
      this.animations.set(item, movement)
      movement.onfinish = () => {
        if (this.animations.get(item) === movement) this.animations.delete(item)
      }
    }
  }

  componentWillUnmount() {
    this.reducedMotion?.removeEventListener('change', this.cancelMovements)
    this.cancelMovements()
  }

  private cancelMovements = () => {
    for (const animation of this.animations.values()) {
      animation.onfinish = null
      animation.cancel()
    }
    this.animations.clear()
  }

  render() {
    const { toasts, dismiss, remove } = this.props
    return (
      <div
        ref={this.stack}
        aria-live="polite"
        className="pointer-events-none absolute inset-x-4 bottom-full z-60 mb-4 ml-auto flex max-w-96 flex-col gap-2"
      >
        {toasts.map((toast) => (
          <div key={toast.id}>
            <ToastCard toast={toast} dismiss={dismiss} remove={remove} />
          </div>
        ))}
      </div>
    )
  }
}

export function ToastViewport() {
  const { toasts, dismiss, remove } = useToastState()
  return <ToastStack toasts={toasts} dismiss={dismiss} remove={remove} />
}
