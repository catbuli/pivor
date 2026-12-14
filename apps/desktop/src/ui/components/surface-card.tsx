import type { ComponentProps } from 'react'
import { cn } from '@/lib/utils'
import { surfaceCardStyles } from '../presenters/surface-card'

export function SurfaceCard({
  padding = 'default',
  className,
  ...props
}: ComponentProps<'div'> & { padding?: 'none' | 'default' }) {
  return (
    <div
      data-slot="surface-card"
      data-padding={padding}
      className={cn(surfaceCardStyles.padding[padding], className)}
      {...props}
    />
  )
}

export function SurfaceCardLink({ className, ...props }: ComponentProps<'a'>) {
  return <a className={cn(surfaceCardStyles.link, className)} {...props} />
}
