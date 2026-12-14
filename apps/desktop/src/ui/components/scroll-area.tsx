import {
  useEffect,
  useRef,
  useState,
  type ComponentProps,
  type Ref,
} from 'react'
import { ScrollArea as ScrollAreaPrimitive } from 'radix-ui'
import { cn } from '@/lib/utils'
import { scrollAreaStyles } from '../presenters/scroll-area'

type ScrollAreaProps = ComponentProps<typeof ScrollAreaPrimitive.Root> & {
  viewportRef?: Ref<HTMLDivElement>
  viewportClassName?: string
}

function ScrollArea({
  className,
  children,
  type = 'hover',
  scrollHideDelay = 600,
  viewportRef,
  viewportClassName,
  ...props
}: ScrollAreaProps) {
  const [scrolling, setScrolling] = useState(false)
  const hideTimer = useRef<number | undefined>(undefined)

  useEffect(() => () => window.clearTimeout(hideTimer.current), [])

  const showOnScroll = () => {
    setScrolling(true)
    window.clearTimeout(hideTimer.current)
    hideTimer.current = window.setTimeout(
      () => setScrolling(false),
      scrollHideDelay,
    )
  }

  return (
    <ScrollAreaPrimitive.Root
      data-slot="scroll-area"
      type={type}
      scrollHideDelay={scrollHideDelay}
      className={cn(scrollAreaStyles.root, className)}
      {...props}
    >
      <ScrollAreaPrimitive.Viewport
        data-slot="scroll-area-viewport"
        ref={viewportRef}
        tabIndex={0}
        className={cn(scrollAreaStyles.viewport, viewportClassName)}
        onScroll={type === 'hover' ? showOnScroll : undefined}
        disableImplicitContentElement
      >
        <ScrollAreaPrimitive.Content style={{ display: 'block' }}>
          {children}
        </ScrollAreaPrimitive.Content>
      </ScrollAreaPrimitive.Viewport>
      <ScrollBar
        forceMount={type === 'hover' || undefined}
        data-scrolling={scrolling || undefined}
        className={
          type === 'hover' ? scrollAreaStyles.hoverScrollbar : undefined
        }
      />
      <ScrollAreaPrimitive.Corner />
    </ScrollAreaPrimitive.Root>
  )
}

function ScrollBar({
  className,
  orientation = 'vertical',
  ...props
}: ComponentProps<typeof ScrollAreaPrimitive.Scrollbar>) {
  return (
    <ScrollAreaPrimitive.Scrollbar
      data-slot="scroll-area-scrollbar"
      aria-hidden="true"
      orientation={orientation}
      className={cn(
        scrollAreaStyles.scrollbar,
        scrollAreaStyles.orientation[orientation],
        className,
      )}
      {...props}
    >
      <ScrollAreaPrimitive.Thumb
        data-slot="scroll-area-thumb"
        className={scrollAreaStyles.thumb}
      />
    </ScrollAreaPrimitive.Scrollbar>
  )
}

export { ScrollArea }
