import { useId, type ReactNode } from 'react'
import { cn } from '@/lib/utils'
import { HelpTooltip } from './help-tooltip'

export function SettingRow({
  title,
  htmlFor,
  description,
  hint,
  children,
  className,
  responsive = false,
}: {
  title: ReactNode
  htmlFor?: string
  description?: ReactNode
  hint?: ReactNode
  children: ReactNode | ((descriptionId: string | undefined) => ReactNode)
  className?: string
  responsive?: boolean | 'wide'
}) {
  const id = useId()
  return (
    <div
      data-slot="setting-row"
      className={cn(
        'relative flex justify-between gap-x-3 gap-y-2 px-3.5 py-2.5',
        responsive === 'wide'
          ? 'flex-col items-stretch @xl:flex-row @xl:items-center'
          : responsive
            ? 'flex-col items-stretch @md:flex-row @md:items-center'
            : 'items-center',
        className,
      )}
    >
      <div className="min-w-0 flex-1">
        <div className="flex max-w-full items-center gap-1.5">
          {htmlFor ? (
            <label className="font-medium" htmlFor={htmlFor}>
              {title}
            </label>
          ) : (
            <span className="font-medium">{title}</span>
          )}
          <HelpTooltip content={hint} />
        </div>
        {description && (
          <div
            id={id}
            className="mt-0.5 wrap-anywhere text-xs text-muted-foreground"
          >
            {description}
          </div>
        )}
      </div>
      {children != null && (
        <div
          className={cn(
            'flex min-w-0 max-w-full shrink-0 flex-wrap items-center gap-2',
            responsive === 'wide'
              ? 'justify-start @xl:justify-end'
              : responsive
                ? 'justify-start @md:justify-end'
                : 'justify-end',
          )}
        >
          {typeof children === 'function'
            ? children(description ? id : undefined)
            : children}
        </div>
      )}
    </div>
  )
}
