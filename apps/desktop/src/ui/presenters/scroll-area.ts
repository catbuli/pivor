export const scrollAreaStyles = {
  root: 'relative isolate min-w-0 overflow-hidden',
  viewport: 'size-full min-w-0 focus-visible:-outline-offset-2',
  scrollbar:
    'pointer-events-none z-20 flex touch-none p-0.5 select-none has-data-[slot=scroll-area-thumb]:pointer-events-auto',
  orientation: { vertical: 'h-full w-2.5', horizontal: 'h-2.5 flex-col' },
  hoverScrollbar:
    'invisible opacity-0 transition-[opacity,visibility] duration-(--motion-duration-interactive) ease-(--motion-ease-interactive) data-[scrolling=true]:visible data-[scrolling=true]:opacity-100 data-[state=visible]:visible data-[state=visible]:opacity-100',
  thumb: 'relative flex-1 rounded-full bg-input/80',
}
