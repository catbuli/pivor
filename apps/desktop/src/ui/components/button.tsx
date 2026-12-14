import type { ComponentProps } from 'react'
import { Slot } from 'radix-ui'
import { cn } from '@/lib/utils'
import { buttonStyles, type ButtonPresentation } from '../presenters/button'

export function Button({
  className,
  preset = 'default',
  size = 'default',
  asChild = false,
  ...props
}: ComponentProps<'button'> & ButtonPresentation & { asChild?: boolean }) {
  const Comp = asChild ? Slot.Root : 'button'

  return (
    <Comp
      data-slot="button"
      data-variant={preset}
      data-size={size}
      className={cn(buttonStyles({ preset, size, className }))}
      {...props}
    />
  )
}
