import { duration } from '@/lib/task-progress'
import { useNow } from '@/lib/use-now'

export function ElapsedTime({
  since,
  format,
}: {
  since: string
  format?: (time: string) => string
}) {
  const time = duration(useNow() - Date.parse(since))
  return format ? format(time) : time
}
