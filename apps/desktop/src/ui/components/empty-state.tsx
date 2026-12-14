import type { ReactNode } from 'react'
import { cn } from '@/lib/utils'
import { emptyStatePresets } from '../presenters/empty-state'

export function EmptyState({
  title,
  description,
  preset = 'inline',
  icon,
  action,
  className,
}: {
  title: string
  description?: string
  preset?: keyof typeof emptyStatePresets
  icon?: ReactNode
  action?: ReactNode
  className?: string
}) {
  const styles = emptyStatePresets[preset]
  if (!('content' in styles)) {
    return (
      <p role="status" className={cn(styles.root, className)}>
        {title}
      </p>
    )
  }

  return (
    <div className={cn(styles.root, className)}>
      {icon && (
        <span className={styles.icon} aria-hidden="true">
          {icon}
        </span>
      )}
      <div className={styles.content} role="status">
        <p className={styles.title}>{title}</p>
        {description && <p className={styles.description}>{description}</p>}
      </div>
      {action}
    </div>
  )
}
