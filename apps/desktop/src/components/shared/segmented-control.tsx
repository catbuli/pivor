import { useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { Tabs, ToggleGroup } from 'radix-ui'
import { cn } from '@/lib/utils'

type Option<T extends string> = { id: T; label: ReactNode; disabled?: boolean }

const groupClass =
  'relative isolate inline-flex h-7 w-max shrink-0 items-center gap-0.5 rounded-lg border border-border bg-rail p-0.5'
const itemClass =
  'relative z-10 flex h-full shrink-0 cursor-pointer items-center justify-center gap-1 rounded-md px-2 text-xs font-medium whitespace-nowrap text-muted-foreground tabular-nums transition-interactive focus-visible:-outline-offset-2 enabled:hover:text-foreground disabled:cursor-not-allowed disabled:opacity-50 data-[state=active]:text-foreground data-[state=on]:text-foreground'

type Indicator = { left: number; width: number }

function useSegmentIndicator() {
  const group = useRef<HTMLDivElement>(null)
  const [indicator, setIndicator] = useState<Indicator | null>(null)

  useLayoutEffect(() => {
    const element = group.current
    if (!element) return

    const measure = () => {
      const active = element.querySelector<HTMLElement>(
        '[data-segment][data-state=active], [data-segment][data-state=on]',
      )
      const next =
        active && active.offsetWidth > 0
          ? { left: active.offsetLeft, width: active.offsetWidth }
          : null
      setIndicator((current) =>
        current?.left === next?.left && current?.width === next?.width
          ? current
          : next,
      )
    }
    const resize = new ResizeObserver(measure)
    const observeItems = () => {
      resize.disconnect()
      resize.observe(element)
      element.querySelectorAll('[data-segment]').forEach((item) => {
        resize.observe(item)
      })
    }
    const mutations = new MutationObserver((records) => {
      if (records.some((record) => record.type === 'childList')) observeItems()
      measure()
    })
    observeItems()
    measure()
    mutations.observe(element, {
      subtree: true,
      childList: true,
      characterData: true,
      attributes: true,
      attributeFilter: ['data-state'],
    })

    return () => {
      resize.disconnect()
      mutations.disconnect()
    }
  }, [])

  return { group, indicator }
}

export function SegmentedControl<T extends string>({
  label,
  options,
  className,
  disabled = false,
  describedBy,
  appearance = 'segmented',
  ...props
}: {
  label: string
  options: readonly Option<T>[]
  className?: string
  disabled?: boolean
  describedBy?: string
  appearance?: 'segmented' | 'underline'
} & (
  { kind: 'tabs' } | { kind?: 'filter'; value: T; onChange: (value: T) => void }
)) {
  const underline = appearance === 'underline'
  const classes = cn(
    underline
      ? 'relative isolate inline-flex h-10 items-center gap-2 @sm:gap-4'
      : groupClass,
    className,
  )
  const triggerClass = cn(itemClass, underline && 'px-0.5 text-sm')
  const { group, indicator } = useSegmentIndicator()
  const slider = indicator && (
    <span
      aria-hidden="true"
      data-slot="segment-indicator"
      className={cn(
        'pointer-events-none absolute left-0 transition-slide',
        underline
          ? 'bottom-0 h-0.5 rounded-full bg-brand'
          : 'inset-y-0.5 rounded-md bg-segment shadow-navigation',
      )}
      style={{
        width: indicator.width,
        transform: `translateX(${indicator.left}px)`,
      }}
    />
  )
  if (props.kind === 'tabs') {
    return (
      <Tabs.List
        ref={group}
        aria-label={label}
        aria-describedby={describedBy}
        className={classes}
      >
        {slider}
        {options.map(({ id, label, disabled: optionDisabled }) => (
          <Tabs.Trigger
            key={id}
            data-segment=""
            value={id}
            disabled={disabled || optionDisabled}
            className={triggerClass}
          >
            {label}
          </Tabs.Trigger>
        ))}
      </Tabs.List>
    )
  }
  return (
    <ToggleGroup.Root
      ref={group}
      aria-label={label}
      aria-describedby={describedBy}
      className={classes}
      type="single"
      disabled={disabled}
      value={props.value}
      onValueChange={(value) => {
        if (value) props.onChange(value as T)
      }}
    >
      {slider}
      {options.map(({ id, label, disabled: optionDisabled }) => (
        <ToggleGroup.Item
          key={id}
          data-segment=""
          value={id}
          disabled={optionDisabled}
          className={triggerClass}
        >
          {label}
        </ToggleGroup.Item>
      ))}
    </ToggleGroup.Root>
  )
}
