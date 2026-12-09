import {
  useEffect,
  useRef,
  useState,
  type ComponentProps,
  type Ref,
} from 'react'
import { ScrollArea as ScrollAreaPrimitive } from 'radix-ui'
import { cn } from '@/lib/utils'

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
      className={cn('relative isolate min-w-0 overflow-hidden', className)}
      {...props}
    >
      <ScrollAreaPrimitive.Viewport
        data-slot="scroll-area-viewport"
        ref={viewportRef}
        tabIndex={0}
        className={cn(
          'size-full min-w-0 focus-visible:-outline-offset-2',
          viewportClassName,
        )}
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
        className={cn(
          type === 'hover' &&
            'invisible opacity-0 transition-[opacity,visibility] duration-(--motion-duration-interactive) ease-(--motion-ease-interactive) data-[scrolling=true]:visible data-[scrolling=true]:opacity-100 data-[state=visible]:visible data-[state=visible]:opacity-100',
        )}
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
        'pointer-events-none z-20 flex touch-none p-0.5 select-none has-data-[slot=scroll-area-thumb]:pointer-events-auto',
        orientation === 'vertical' ? 'h-full w-2.5' : 'h-2.5 flex-col',
        className,
      )}
      {...props}
    >
      <ScrollAreaPrimitive.Thumb
        data-slot="scroll-area-thumb"
        className="relative flex-1 rounded-full bg-input/80"
      />
    </ScrollAreaPrimitive.Scrollbar>
  )
}

export { ScrollArea }
