import type { ComponentProps } from 'react'
import { cn } from '@/lib/utils'

export const surfaceClass =
  'min-w-0 overflow-hidden rounded-xl border border-border bg-surface shadow-surface'

export function SurfaceCard({
  padding = 'default',
  className,
  ...props
}: ComponentProps<'div'> & { padding?: 'none' | 'default' }) {
  return (
    <div
      data-slot="surface-card"
      data-padding={padding}
      className={cn(surfaceClass, padding === 'default' && 'p-5', className)}
      {...props}
    />
  )
}
