'use client'

import { cn } from 'cn'
import { fieldStyles, type FieldPresentation } from '../presenters/field'
import { Label } from './label'

function FieldSet({ className, ...props }: React.ComponentProps<'fieldset'>) {
  return (
    <fieldset
      data-slot="field-set"
      className={cn(fieldStyles.fieldset, className)}
      {...props}
    />
  )
}

function Field({
  className,
  orientation = 'vertical',
  ...props
}: React.ComponentProps<'div'> & FieldPresentation) {
  return (
    <div
      role="group"
      data-slot="field"
      data-orientation={orientation}
      className={cn(fieldStyles.root({ orientation }), className)}
      {...props}
    />
  )
}

function FieldLabel({
  className,
  ...props
}: React.ComponentProps<typeof Label>) {
  return (
    <Label
      data-slot="field-label"
      className={cn(fieldStyles.label, className)}
      {...props}
    />
  )
}

export { Field, FieldLabel, FieldSet }
