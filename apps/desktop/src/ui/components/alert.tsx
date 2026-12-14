import * as React from 'react'
import { cn } from 'cn'
import { alertStyles, type AlertPresentation } from '../presenters/alert'

function Alert({
  className,
  preset,
  ...props
}: React.ComponentProps<'div'> & AlertPresentation) {
  return (
    <div
      data-slot="alert"
      role="alert"
      className={cn(alertStyles.root({ preset }), className)}
      {...props}
    />
  )
}

function AlertTitle({ className, ...props }: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="alert-title"
      className={cn(alertStyles.title, className)}
      {...props}
    />
  )
}

function AlertDescription({
  className,
  ...props
}: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="alert-description"
      className={cn(alertStyles.description, className)}
      {...props}
    />
  )
}

export { Alert, AlertTitle, AlertDescription }
