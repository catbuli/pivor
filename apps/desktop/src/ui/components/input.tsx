import * as React from 'react'
import { cn } from 'cn'
import { inputStyles } from '../presenters/form-controls'

function Input({ className, type, ...props }: React.ComponentProps<'input'>) {
  return (
    <input
      type={type}
      data-slot="input"
      className={cn(inputStyles.root, className)}
      {...props}
    />
  )
}

export { Input }
