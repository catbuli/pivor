import { Check, ChevronDown, ChevronLeft, ChevronRight } from 'lucide-react'
import { DropdownMenu } from 'radix-ui'
import type { SessionTaskSummary } from '@/bindings'
import { Button } from '@/ui/components/button'
import { useI18n } from '@/i18n'
import { taskStateName } from '@/lib/task-labels'

const itemClass =
  'flex cursor-pointer items-center gap-2 rounded-md px-2 py-2 text-sm outline-none data-[highlighted]:bg-accent'

function focusTurn(item: HTMLDivElement | null) {
  if (!item) return
  const frame = requestAnimationFrame(() => {
    item.focus({ preventScroll: true })
    item.scrollIntoView({ block: 'nearest' })
  })
  return () => cancelAnimationFrame(frame)
}

export function TaskTurnPicker({
  turns,
  selectedId,
  offset,
  total,
  disabled,
  hasNext,
  onSelect,
  onPage,
}: {
  turns: SessionTaskSummary[]
  selectedId?: string
  offset: number
  total: number
  disabled: boolean
  hasNext: boolean
  onSelect: (id: string) => void
  onPage: (direction: 'previous' | 'next') => void
}) {
  const { t } = useI18n()
  const current = turns.findIndex((turn) => turn.id === selectedId)
  const turnLabel = (index: number) =>
    t('session.turn', { count: offset + index + 1 })
  const step = (delta: number) => {
    const target = turns[current + delta]
    if (target) onSelect(target.id)
    else onPage(delta < 0 ? 'previous' : 'next')
  }

  return (
    <div
      role="group"
      aria-label={t('session.turns')}
      className="flex shrink-0 items-center"
    >
      <Button
        type="button"
        size="icon-xs"
        preset="ghost"
        className="hidden @md:flex"
        aria-label={t('session.previousTurn')}
        title={t('session.previousTurn')}
        disabled={disabled || current < 0 || offset + current === 0}
        onClick={() => step(-1)}
      >
        <ChevronLeft />
      </Button>
      <DropdownMenu.Root>
        <DropdownMenu.Trigger asChild>
          <Button
            type="button"
            size="xs"
            preset="ghost"
            className="group tabular-nums data-[state=open]:bg-accent"
            disabled={disabled}
          >
            {current >= 0 ? turnLabel(current) : t('session.turns')}
            <span className="text-muted-foreground @max-sm:sr-only">
              / {total}
            </span>
            <ChevronDown className="text-muted-foreground transition-disclosure group-data-[state=open]:rotate-180" />
          </Button>
        </DropdownMenu.Trigger>
        <DropdownMenu.Portal>
          <DropdownMenu.Content
            align="end"
            sideOffset={4}
            collisionPadding={12}
            className="z-30 max-h-[min(--spacing(96),var(--radix-dropdown-menu-content-available-height))] w-88 max-w-(--radix-dropdown-menu-content-available-width) origin-(--radix-dropdown-menu-content-transform-origin) animate-popover-in overflow-y-auto rounded-xl border border-[var(--hairline-strong,var(--line))] bg-[var(--surface-raised,var(--surface))] p-1 text-foreground shadow-floating"
          >
            {offset > 0 && (
              <DropdownMenu.Item
                className={itemClass}
                onSelect={() => onPage('previous')}
              >
                <ChevronLeft className="size-3.5" />
                {t('history.previousPage', { label: t('session.turnsLabel') })}
              </DropdownMenu.Item>
            )}
            <DropdownMenu.RadioGroup
              value={selectedId}
              onValueChange={onSelect}
            >
              {turns.map((turn, index) => (
                <DropdownMenu.RadioItem
                  key={turn.id}
                  value={turn.id}
                  ref={index === current ? focusTurn : undefined}
                  title={turn.prompt_preview}
                  className={itemClass}
                >
                  <span className="flex size-3.5 shrink-0 items-center">
                    <DropdownMenu.ItemIndicator>
                      <Check className="size-3.5 text-brand" />
                    </DropdownMenu.ItemIndicator>
                  </span>
                  <span className="shrink-0 text-xs tabular-nums">
                    {turnLabel(index)}
                  </span>
                  {turn.agent_name && (
                    <span className="max-w-24 shrink-0 truncate rounded bg-muted px-1.5 py-0.5 text-[11px] text-foreground">
                      {turn.agent_name}
                    </span>
                  )}
                  <span className="truncate">{turn.prompt_preview}</span>
                  <span className="ml-auto shrink-0 text-xs text-muted-foreground">
                    {taskStateName(turn.state)}
                  </span>
                </DropdownMenu.RadioItem>
              ))}
            </DropdownMenu.RadioGroup>
            {hasNext && (
              <DropdownMenu.Item
                className={itemClass}
                onSelect={() => onPage('next')}
              >
                <ChevronRight className="size-3.5" />
                {t('history.nextPage', { label: t('session.turnsLabel') })}
              </DropdownMenu.Item>
            )}
          </DropdownMenu.Content>
        </DropdownMenu.Portal>
      </DropdownMenu.Root>
      <Button
        type="button"
        size="icon-xs"
        preset="ghost"
        className="hidden @md:flex"
        aria-label={t('session.nextTurn')}
        title={t('session.nextTurn')}
        disabled={
          disabled || current < 0 || (current === turns.length - 1 && !hasNext)
        }
        onClick={() => step(1)}
      >
        <ChevronRight />
      </Button>
    </div>
  )
}
