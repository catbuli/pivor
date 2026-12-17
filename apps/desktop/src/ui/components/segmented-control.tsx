import { useLayoutEffect, useRef, type ReactNode } from 'react'
import { Tabs, ToggleGroup } from 'radix-ui'
import { cn } from '@/lib/utils'
import { segmentedControlPresets } from '../presenters/segmented-control'

type Option<T extends string> = { id: T; label: ReactNode; disabled?: boolean }

function useSegmentIndicator(kind: 'tabs' | 'filter' | undefined) {
  const group = useRef<HTMLDivElement>(null)
  const indicator = useRef<HTMLSpanElement>(null)

  useLayoutEffect(() => {
    const element = group.current
    const slider = indicator.current
    if (!element || !slider) return

    const measure = (animate = false) => {
      const active = element.querySelector<HTMLElement>(
        '[data-segment][data-state=active], [data-segment][data-state=on]',
      )
      if (!active?.offsetWidth) {
        slider.hidden = true
        return
      }

      const slide = animate && !slider.hidden
      slider.hidden = false
      const scale = active.offsetWidth / slider.offsetWidth
      const transform = `translate3d(${active.offsetLeft}px, 0, 0) scaleX(${scale})`
      if (slide && slider.style.transform === transform) return

      slider.style.transition = slide ? '' : 'none'
      slider.style.transform = transform
      if (!slide) void getComputedStyle(slider).transform
    }
    const resize = new ResizeObserver(() => measure())
    const observeItems = () => {
      resize.disconnect()
      resize.observe(element)
      element.querySelectorAll('[data-segment]').forEach((item) => {
        resize.observe(item)
      })
    }
    const mutations = new MutationObserver((records) => {
      if (records.some((record) => record.type === 'childList')) observeItems()
      measure(records.every(({ type }) => type === 'attributes'))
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
  }, [kind])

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
  const { group, indicator } = useSegmentIndicator(props.kind)
  const slider = (
    <span
      ref={indicator}
      aria-hidden="true"
      data-slot="segment-indicator"
      hidden
      className={styles.indicator}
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
