type Observer = (visible: boolean) => void

const observers = new Set<Observer>()
let visible: boolean

export function isPageVisible() {
  return document.visibilityState === 'visible'
}

function visibilityChanged() {
  const next = isPageVisible()
  if (visible === next) return
  visible = next
  for (const observer of observers) observer(visible)
}

export function observePageVisibility(observer: Observer) {
  if (!observers.size) {
    visible = isPageVisible()
    document.addEventListener('visibilitychange', visibilityChanged)
  }
  observers.add(observer)
  return () => {
    observers.delete(observer)
    if (!observers.size)
      document.removeEventListener('visibilitychange', visibilityChanged)
  }
}
