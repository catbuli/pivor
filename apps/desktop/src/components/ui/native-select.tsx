import * as React from 'react'
import { cn } from 'cn'
import { ChevronDownIcon } from 'lucide-react'

function NativeSelect({
  className,
  size = 'default',
  ...props
}: Omit<React.ComponentProps<'select'>, 'size'> & { size?: 'sm' | 'default' }) {
  return (
    <div
      className="group/native-select relative w-full has-[select:disabled]:opacity-50"
      data-slot="native-select-wrapper"
    >
      <select
        data-slot="native-select"
        data-size={size}
        className={cn(
          'h-7.5 w-full min-w-0 cursor-pointer appearance-none rounded-md border border-input control-inset shadow-inset px-2.5 py-1 pr-7 text-sm transition-interactive outline-none selection:bg-selected selection:text-foreground placeholder:text-muted-foreground enabled:hover:bg-accent enabled:hover:border-brand/50 disabled:pointer-events-none disabled:cursor-not-allowed data-[size=sm]:h-7 data-[size=sm]:text-xs',
          'focus-visible:border-brand focus-visible:ring-3 focus-visible:ring-ring',
          'aria-invalid:border-destructive aria-invalid:ring-destructive/20 dark:aria-invalid:ring-destructive/40',
          className,
        )}
        {...props}
      />
      <ChevronDownIcon
        className="pointer-events-none absolute top-1/2 right-2 size-3.5 -translate-y-1/2 text-muted-foreground select-none"
        aria-hidden="true"
        data-slot="native-select-icon"
      />
    </div>
  )
}

function NativeSelectOption({
  className,
  ...props
}: React.ComponentProps<'option'>) {
  return (
    <option data-slot="native-select-option" className={className} {...props} />
  )
}

export { NativeSelect, NativeSelectOption }
