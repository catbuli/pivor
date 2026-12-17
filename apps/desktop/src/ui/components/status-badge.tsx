import type { ReactNode } from 'react'
import { CircleAlert, CircleCheck, CircleX } from 'lucide-react'
import { cn } from '@/lib/utils'
import { statusStyles } from '../presenters/status-badge'

export type StatusTone = keyof typeof statusStyles.tones

function defaultBadgeIcon(tone: StatusTone, animate: boolean) {
  if (tone === 'success') {
    return (
      <CircleCheck
        aria-hidden="true"
        className={cn(statusStyles.icon, animate && statusStyles.feedback)}
      />
    )
  }
  if (tone === 'danger') {
    return <CircleX aria-hidden="true" className={statusStyles.icon} />
  }
  if (tone === 'warning') {
    return <CircleAlert aria-hidden="true" className={statusStyles.icon} />
  }
  if (tone === 'info') {
    return (
      <span className={statusStyles.runningDot} aria-hidden="true">
        {animate && <span className={statusStyles.pulse} />}
      </span>
    )
  }
  return null
}

export function StatusDot({
  tone,
  children,
  className,
  pulse = true,
}: {
  tone: StatusTone
  children?: ReactNode
  className?: string
  pulse?: boolean
}) {
  return (
    <span className={cn(statusStyles.dotGroup, className)}>
      <span
        className={cn(statusStyles.dot, statusStyles.tones[tone].dot)}
        aria-hidden="true"
      >
        {tone === 'info' && pulse && <span className={statusStyles.pulse} />}
      </span>
      {children}
    </span>
  )
}

export function StatusBadge({
  tone,
  children,
  animate = true,
  icon = 'auto',
}: {
  tone: StatusTone
  children: ReactNode
  animate?: boolean
  icon?: 'auto' | 'none' | ReactNode
}) {
  const leading =
    icon === 'none'
      ? null
      : icon === 'auto'
        ? defaultBadgeIcon(tone, animate)
        : icon
  return (
    <span className={cn(statusStyles.badge, statusStyles.tones[tone].badge)}>
      {leading}
      <span className={statusStyles.label}>{children}</span>
    </span>
  )
}
