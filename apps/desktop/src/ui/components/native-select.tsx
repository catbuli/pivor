import * as React from 'react'
import { cn } from 'cn'
import { ChevronDownIcon } from 'lucide-react'
import { nativeSelectStyles } from '../presenters/form-controls'

function NativeSelect({
  className,
  size = 'default',
  ...props
}: Omit<React.ComponentProps<'select'>, 'size'> & { size?: 'sm' | 'default' }) {
  return (
    <div
      className={nativeSelectStyles.wrapper}
      data-slot="native-select-wrapper"
    >
      <select
        data-slot="native-select"
        data-size={size}
        className={cn(nativeSelectStyles.root, className)}
        {...props}
      />
      <ChevronDownIcon
        className={nativeSelectStyles.icon}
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
