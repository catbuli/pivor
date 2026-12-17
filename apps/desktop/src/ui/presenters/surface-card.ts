import { cn } from '@/lib/utils'

const surface =
  'min-w-0 overflow-hidden rounded-xl border border-border bg-surface shadow-surface'

export const surfaceCardStyles = {
  padding: { default: cn(surface, 'p-5'), none: surface },
  link: cn(
    surface,
    'group flex cursor-pointer items-center gap-3 p-4 transition-interactive hover:border-hairline-strong hover:bg-accent focus-visible:outline-brand',
  ),
}
