import type { ComponentProps, ReactNode } from 'react'
import { cn } from '@/lib/utils'
import { CopyButton } from '@/components/shared/copy-button'

type KeyValue = {
  label: string
  value: ReactNode
  mono?: boolean
  copy?: string
}

const columnsClass = {
  2: 'sm:grid-cols-2',
  3: 'sm:grid-cols-3',
  4: 'sm:grid-cols-2 compact:grid-cols-4',
}

export function KeyValueList({
  items,
  layout = 'grid',
  columns = 2,
  className,
  ...props
}: ComponentProps<'dl'> & {
  items: KeyValue[]
  layout?: 'grid' | 'list'
  columns?: 2 | 3 | 4
}) {
  return (
    <dl
      className={cn(
        'min-w-0 text-xs tabular-nums',
        layout === 'grid'
          ? ['grid gap-x-4 gap-y-3', columnsClass[columns]]
          : 'divide-y divide-border',
        className,
      )}
      {...props}
    >
      {items.map(({ label, value, mono, copy }) => (
        <div
          key={label}
          className={cn(
            'min-w-0',
            layout === 'list' &&
              'grid grid-cols-[minmax(0,1fr)_minmax(0,2fr)] items-start gap-2 py-2 first:pt-0 last:pb-0',
          )}
        >
          <dt
            className={cn('text-muted-foreground', layout === 'grid' && 'pb-1')}
          >
            {label}
          </dt>
          <dd className="flex min-w-0 items-start gap-1">
            <div
              className={cn(
                'min-w-0 wrap-anywhere select-text',
                mono && 'font-mono',
              )}
            >
              {value}
            </div>
            {copy && <CopyButton text={copy} label={label} />}
          </dd>
        </div>
      ))}
    </dl>
  )
}
