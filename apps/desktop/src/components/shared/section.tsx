import { useId, type ComponentProps, type ReactNode, type Ref } from 'react'

import type { LucideIcon } from 'lucide-react'
import { HelpTooltip } from './help-tooltip'

export function Section({
  icon: Icon,
  title,
  hint,
  actions,
  headingRef,
  headingLevel: Heading = 'h2',
  className,
  children,
  ...props
}: Omit<ComponentProps<'section'>, 'title'> & {
  icon?: LucideIcon
  title: ReactNode
  hint?: ReactNode
  actions?: ReactNode
  headingRef?: Ref<HTMLHeadingElement>
  headingLevel?: 'h2' | 'h3'
}) {
  const id = useId()
  return (
    <section className={className} aria-labelledby={id} {...props}>
      <div className="flex min-h-7 flex-wrap items-center justify-between gap-x-2 gap-y-1 pb-2">
        <div className="inline-flex items-center gap-1.5">
          <Heading
            id={id}
            ref={headingRef}
            tabIndex={headingRef ? -1 : undefined}
            className="flex items-center gap-2 text-wordmark leading-5 font-semibold tracking-tight"
          >
            {Icon && (
              <Icon
                aria-hidden="true"
                className="size-4.5 text-muted-foreground"
                strokeWidth={1.75}
              />
            )}
            {title}
          </Heading>
          <HelpTooltip content={hint} />
        </div>
        {actions != null && (
          <div className="flex min-w-0 items-center gap-2 text-xs text-muted-foreground tabular-nums">
            {actions}
          </div>
        )}
      </div>
      {children}
    </section>
  )
}
