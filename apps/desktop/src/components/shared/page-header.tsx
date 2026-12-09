import type { ReactNode } from 'react'
import { cn } from '@/lib/utils'

export function PageHeader({
  title,
  left,
  badge,
  actions,
  children,
  className,
}: {
  title: string
  left?: ReactNode
  badge?: ReactNode
  actions?: ReactNode
  children?: ReactNode
  className?: string
}) {
  return (
    <header
      className={cn(
        'flex h-13 shrink-0 items-center justify-between gap-3 border-b border-border bg-background px-6 max-compact:px-4',
        children &&
          'max-workspace:h-auto max-workspace:flex-wrap max-workspace:gap-y-0',
        className,
      )}
      data-tauri-drag-region
    >
      <div
        className={cn(
          'flex min-w-0 items-center gap-2.5',
          badge && 'max-sm:grid max-sm:grid-rows-2 max-sm:gap-y-0',
          children && 'shrink-0 max-workspace:h-13',
        )}
        data-tauri-drag-region="deep"
      >
        {left && <span className="row-span-2 flex shrink-0">{left}</span>}
        <h1
          title={title}
          className={cn(
            'truncate text-xl font-semibold tracking-tight text-foreground max-compact:text-lg',
            badge && 'max-sm:col-start-2 max-sm:text-wordmark',
          )}
        >
          {title}
        </h1>
        {badge && <span className="flex max-sm:col-start-2">{badge}</span>}
      </div>
      {children && (
        <div
          className="min-w-0 flex-1 max-workspace:order-last max-workspace:basis-full"
          data-tauri-drag-region="false"
        >
          {children}
        </div>
      )}
      {actions && (
        <div
          className="flex shrink-0 items-center gap-2"
          data-tauri-drag-region="false"
        >
          {actions}
        </div>
      )}
    </header>
  )
}
