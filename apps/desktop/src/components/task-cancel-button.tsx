import { useI18n } from '@/i18n'
import { CircleStop, LoaderCircle } from 'lucide-react'
import type { TaskRecord } from '@/bindings'
import { Button } from '@/ui/components/button'
import { cn } from '@/lib/utils'

export function TaskCancelButton({
  task,
  offline,
  cancelling,
  compact = false,
  onCancel,
}: {
  task: TaskRecord
  offline: boolean
  cancelling: string | null
  compact?: boolean
  onCancel: (task: TaskRecord, button: HTMLButtonElement) => void
}) {
  const { t } = useI18n()
  const progress =
    task.state === 'cancelling'
      ? t('history.cancelling')
      : cancelling === task.id
        ? t('history.requesting')
        : null
  return (
    <Button
      type="button"
      size={compact ? 'icon-xs' : 'sm'}
      preset="ghost"
      className="relative text-muted-foreground hover:bg-danger-subtle hover:text-danger aria-busy:opacity-100"
      disabled={offline || !!cancelling || task.state === 'cancelling'}
      aria-busy={!!progress}
      aria-label={
        progress ?? t('history.cancelWithPrompt', { prompt: task.prompt })
      }
      title={progress ?? t('history.cancelTask')}
      onClick={(event) => onCancel(task, event.currentTarget)}
    >
      <span
        aria-hidden="true"
        className={cn(
          'inline-flex items-center gap-1',
          progress && 'invisible',
        )}
      >
        <CircleStop className="size-4 [&_rect]:fill-current" />
        {!compact && t('common.cancel')}
      </span>
      {progress && (
        <LoaderCircle aria-hidden="true" className="absolute size-4 spin" />
      )}
    </Button>
  )
}
