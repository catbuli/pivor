import * as React from 'react'
import { cn } from 'cn'
import { textareaStyles } from '../presenters/form-controls'

function Textarea({ className, ...props }: React.ComponentProps<'textarea'>) {
  return (
    <textarea
      data-slot="textarea"
      className={cn(textareaStyles.root, className)}
      {...props}
    />
  )
}

export { Textarea }
