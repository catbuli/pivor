import type { ReactNode } from 'react'
import { cn } from '@/lib/utils'

const tones = {
  success: { badge: 'bg-success-subtle text-success', dot: 'bg-success-fill' },
  info: { badge: 'bg-info-subtle text-info', dot: 'bg-info' },
  warning: { badge: 'bg-warning-subtle text-warning', dot: 'bg-warning' },
  danger: { badge: 'bg-danger-subtle text-danger', dot: 'bg-danger' },
  muted: { badge: 'bg-rail text-muted-foreground', dot: 'bg-muted-foreground' },
}

export type StatusTone = keyof typeof tones

export function StatusDot({
  tone,
  children,
  className,
}: {
  tone: StatusTone
  children?: ReactNode
  className?: string
}) {
  return (
    <span
      className={cn(
        'inline-flex shrink-0 items-center gap-1.5 whitespace-nowrap text-xs',
        className,
      )}
    >
      <span
        className={cn('size-1.75 shrink-0 rounded-full', tones[tone].dot)}
        aria-hidden="true"
      />
      {children}
    </span>
  )
}

export function StatusBadge({
  tone,
  children,
}: {
  tone: StatusTone
  children: ReactNode
}) {
  return (
    <span
      className={cn(
        'inline-flex shrink-0 items-center whitespace-nowrap rounded-full px-2 py-0.5 text-xs font-medium tabular-nums',
        tones[tone].badge,
      )}
    >
      {children}
    </span>
  )
}
