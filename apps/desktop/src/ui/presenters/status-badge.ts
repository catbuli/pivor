export const statusStyles = {
  badge:
    'inline-flex min-h-5.5 shrink-0 items-center justify-center gap-1 whitespace-nowrap rounded-full px-2 py-0.5 text-xs font-medium tabular-nums',
  dotGroup:
    'inline-flex shrink-0 items-center gap-1.5 whitespace-nowrap text-xs',
  dot: 'relative block size-1.75 shrink-0 rounded-full',
  runningDot: 'relative mx-0.5 block size-1.5 shrink-0 rounded-full bg-current',
  pulse:
    'pointer-events-none absolute -inset-0.75 rounded-full bg-info motion-safe:animate-status-breathe',
  icon: 'block size-3 shrink-0',
  label: 'status-badge-label',
  feedback: 'motion-safe:animate-feedback-pop',
  tones: {
    success: {
      badge: 'bg-success-subtle text-success',
      dot: 'bg-success-fill',
    },
    info: { badge: 'bg-info-subtle text-info', dot: 'bg-info' },
    warning: { badge: 'bg-warning-subtle text-warning', dot: 'bg-warning' },
    danger: { badge: 'bg-danger-subtle text-danger', dot: 'bg-danger' },
    muted: {
      badge: 'bg-rail text-muted-foreground',
      dot: 'bg-muted-foreground',
    },
  },
}
