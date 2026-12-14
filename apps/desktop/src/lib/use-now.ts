import { useEffect, useState } from 'react'
import { observeClock } from '@/lib/clock'

export const nextSecond = (now: number) => Math.floor(now / 1000) * 1000 + 1000

export function useNow(
  nextTick: ((now: number) => number) | null = nextSecond,
) {
  const [now, setNow] = useState(Date.now)
  useEffect(
    () => (nextTick ? observeClock(setNow, nextTick) : undefined),
    [nextTick],
  )
  return now
}

export function useElapsedNow(running: boolean) {
  return useNow(running ? nextSecond : null)
}
