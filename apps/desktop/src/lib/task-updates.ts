import { subscribeTaskStream } from '@/api'
import type { TaskStreamEvent } from '@/bindings'

type Observer = (connected: boolean, event?: TaskStreamEvent) => void

const observers = new Set<Observer>()
let connected = false

export function taskPollInterval() {
  return connected ? 20_000 : 4_000
}

export function observeTaskUpdates(observer: Observer) {
  observers.add(observer)
  return () => {
    observers.delete(observer)
  }
}

export function startTaskUpdates(onNotice: (event: TaskStreamEvent) => void) {
  function setConnected(next: boolean) {
    if (connected === next) return
    connected = next
    for (const observer of observers) observer(connected)
  }

  const close = subscribeTaskStream((event) => {
    if (event.notice) {
      onNotice(event)
      return
    }
    for (const observer of observers) observer(connected, event)
  }, setConnected)
  return () => {
    close()
    setConnected(false)
  }
}
