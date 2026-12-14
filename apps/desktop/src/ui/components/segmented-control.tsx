import { useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { Tabs, ToggleGroup } from 'radix-ui'
import { cn } from '@/lib/utils'
import { segmentedControlPresets } from '../presenters/segmented-control'

type Option<T extends string> = { id: T; label: ReactNode; disabled?: boolean }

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
  preset = 'segmented',
  ...props
}: {
  label: string
  options: readonly Option<T>[]
  className?: string
  disabled?: boolean
  describedBy?: string
  preset?: keyof typeof segmentedControlPresets
} & (
  { kind: 'tabs' } | { kind?: 'filter'; value: T; onChange: (value: T) => void }
)) {
  const styles = segmentedControlPresets[preset]
  const classes = cn(styles.root, className)
  const { group, indicator } = useSegmentIndicator()
  const slider = indicator && (
    <span
      aria-hidden="true"
      data-slot="segment-indicator"
      className={styles.indicator}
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
            className={styles.item}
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
          className={styles.item}
        >
          {label}
        </ToggleGroup.Item>
      ))}
    </ToggleGroup.Root>
  )
}
