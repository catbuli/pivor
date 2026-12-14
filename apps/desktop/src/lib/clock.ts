import { isPageVisible, observePageVisibility } from '@/lib/page-visibility'

type Subscriber = {
  update: (now: number) => void
  nextTick: (now: number) => number
  due: number
}

const subscribers = new Set<Subscriber>()
let timer: ReturnType<typeof setTimeout> | undefined
let scheduledFor = Infinity
let stopVisibility: (() => void) | undefined

function tick(now: number, resumed = false) {
  for (const subscriber of subscribers) {
    if (!resumed && now < subscriber.due) continue
    subscriber.due = subscriber.nextTick(now)
    subscriber.update(now)
  }
  schedule()
}

function schedule() {
  let due = Infinity
  if (subscribers.size && isPageVisible()) {
    for (const subscriber of subscribers) due = Math.min(due, subscriber.due)
  }
  if (due === scheduledFor) return
  clearTimeout(timer)
  timer = undefined
  scheduledFor = due
  if (Number.isFinite(due))
    timer = setTimeout(
      () => {
        scheduledFor = Infinity
        if (isPageVisible()) tick(Date.now())
      },
      Math.min(2_147_483_647, Math.max(0, due - Date.now())),
    )
}

export function observeClock(
  update: Subscriber['update'],
  nextTick: Subscriber['nextTick'],
) {
  const now = Date.now()
  const subscriber = { update, nextTick, due: nextTick(now) }
  stopVisibility ??= observePageVisibility((visible) => {
    if (visible) tick(Date.now(), true)
    else schedule()
  })
  subscribers.add(subscriber)
  if (isPageVisible()) update(now)
  schedule()
  return () => {
    subscribers.delete(subscriber)
    if (!subscribers.size) {
      stopVisibility?.()
      stopVisibility = undefined
    }
    schedule()
  }
}
