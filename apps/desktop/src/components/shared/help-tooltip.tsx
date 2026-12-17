import type { ReactNode } from 'react'
import { CircleHelp } from 'lucide-react'
import { useI18n } from '@/i18n'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/ui/components/tooltip'

export function HelpTooltip({ content }: { content?: ReactNode }) {
  const { t } = useI18n()
  if (content == null || content === false || content === '') return null

  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <button
          type="button"
          aria-label={t('common.moreInfo')}
          className="inline-flex shrink-0 cursor-pointer items-center justify-center rounded-sm text-muted-foreground/75 transition-interactive hover:text-foreground focus-visible:text-foreground"
        >
          <CircleHelp aria-hidden="true" className="size-3.5" />
        </button>
      </TooltipTrigger>
      <TooltipContent>{content}</TooltipContent>
    </Tooltip>
  )
}
