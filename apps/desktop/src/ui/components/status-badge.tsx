import type { ReactNode } from 'react'
import { cn } from '@/lib/utils'
import { statusStyles } from '../presenters/status-badge'

export type StatusTone = keyof typeof statusStyles.tones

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
    <span className={cn(statusStyles.dotGroup, className)}>
      <span
        className={cn(statusStyles.dot, statusStyles.tones[tone].dot)}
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
    <span className={cn(statusStyles.badge, statusStyles.tones[tone].badge)}>
      {children}
    </span>
  )
}
