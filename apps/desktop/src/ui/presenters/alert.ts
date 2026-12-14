import { cva, type VariantProps } from 'class-variance-authority'

const root = cva(
  'relative grid w-full grid-cols-[0_minmax(0,1fr)] items-start gap-y-0.5 rounded-lg border px-4 py-3 text-sm has-[>svg]:grid-cols-[auto_minmax(0,1fr)] has-[>svg]:gap-x-3 [&>svg]:size-4 [&>svg]:translate-y-0.5 [&>svg]:text-current',
  {
    variants: {
      preset: {
        default: 'bg-card text-card-foreground',
        destructive:
          'bg-card text-destructive *:data-[slot=alert-description]:text-destructive [&>svg]:text-current',
      },
    },
    defaultVariants: { preset: 'default' },
  },
)

export const alertStyles = {
  root,
  title: 'col-start-2 wrap-anywhere min-h-4 font-medium tracking-tight',
  description:
    'col-start-2 grid min-w-0 wrap-anywhere select-text justify-items-start gap-1 text-sm text-muted-foreground [&_p]:leading-relaxed',
}

export type AlertPresentation = VariantProps<typeof root>
