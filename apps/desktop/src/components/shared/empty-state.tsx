import type { ReactNode } from 'react'
import { cn } from '@/lib/utils'

export function EmptyState({
  title,
  description,
  variant = 'inline',
  icon,
  action,
  className,
}: {
  title: string
  description?: string
  variant?: 'inline' | 'panel'
  icon?: ReactNode
  action?: ReactNode
  className?: string
}) {
  if (variant === 'inline') {
    return (
      <p
        role="status"
        className={cn('px-4 py-3 text-xs text-muted-foreground', className)}
      >
        {title}
      </p>
    )
  }

  return (
    <div
      className={cn(
        'grid justify-items-center gap-3 rounded-xl border border-dashed border-border px-4 py-6 text-center',
        className,
      )}
    >
      {icon && (
        <span className="text-muted-foreground" aria-hidden="true">
          {icon}
        </span>
      )}
      <div className="min-w-0 max-w-sm space-y-1.5" role="status">
        <p className="text-wordmark font-semibold">{title}</p>
        {description && (
          <p className="text-sm leading-relaxed text-balance wrap-anywhere text-muted-foreground select-text">
            {description}
          </p>
        )}
      </div>
      {action}
    </div>
  )
}
