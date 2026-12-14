export const statusStyles = {
  badge:
    'inline-flex shrink-0 items-center whitespace-nowrap rounded-full px-2 py-0.5 text-xs font-medium tabular-nums',
  dotGroup:
    'inline-flex shrink-0 items-center gap-1.5 whitespace-nowrap text-xs',
  dot: 'size-1.75 shrink-0 rounded-full',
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
