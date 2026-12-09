import type { ComponentProps } from 'react'
import { cn } from '@/lib/utils'

export function PageShell({
  variant = 'standard',
  className,
  ...props
}: ComponentProps<'div'> & { variant?: 'standard' | 'workspace' }) {
  return (
    <div
      data-page-shell={variant}
      className={cn(
        variant === 'workspace'
          ? 'flex h-full min-h-0 w-full flex-1 flex-col overflow-hidden'
          : 'mx-auto w-full max-w-4xl space-y-6 px-6 pt-6 pb-8 max-compact:px-4 max-compact:pt-5',
        className,
      )}
      {...props}
    />
  )
}
