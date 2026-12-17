import { cn } from '@/lib/utils'

const item =
  'relative z-10 flex h-full shrink-0 cursor-pointer items-center justify-center gap-1 rounded-md px-2 text-xs font-medium whitespace-nowrap text-muted-foreground tabular-nums transition-interactive focus-visible:-outline-offset-2 enabled:hover:text-foreground disabled:cursor-not-allowed disabled:opacity-50 data-[state=active]:text-foreground data-[state=on]:text-foreground'
const indicator =
  'pointer-events-none absolute left-0 w-12 origin-left motion-safe:transition-[transform] motion-safe:duration-[var(--motion-duration-snappy,200ms)] motion-safe:ease-[var(--motion-ease-settle,cubic-bezier(0.2,0.9,0.3,1))]'

export const segmentedControlPresets = {
  segmented: {
    root: 'relative isolate inline-flex h-7 w-max shrink-0 items-center gap-0.5 rounded-lg border border-[color:var(--hairline-strong,var(--line))] bg-rail p-0.5',
    item,
    indicator: cn(
      indicator,
      'inset-y-0.5 rounded-md border border-[color:var(--hairline-highlight,var(--line))] bg-segment shadow-navigation',
    ),
  },
  underline: {
    root: 'relative isolate inline-flex h-10 items-center gap-2 @sm:gap-4',
    item: cn(item, 'px-0.5 text-sm'),
    indicator: cn(indicator, 'bottom-0 h-0.5 rounded-full bg-brand'),
  },
}
