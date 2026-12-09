import { useEffect, useEffectEvent } from 'react'

type Shortcuts = {
  openSettings: () => void
  refresh?: () => void
  focusSearch?: () => void
}

const selectable = '.select-text, [data-selectable="true"], pre, code'

export function useDesktopShortcuts({
  openSettings,
  refresh,
  focusSearch,
}: Shortcuts) {
  const handleKey = useEffectEvent((event: KeyboardEvent) => {
    const mac = navigator.userAgent.includes('Macintosh')
    if (
      event.defaultPrevented ||
      event.isComposing ||
      event.altKey ||
      event.shiftKey ||
      !(mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey)
    )
      return

    const key = event.key.toLowerCase()
    if (![',', 'r', 'f', 'a'].includes(key)) return
    const target =
      event.target instanceof HTMLElement
        ? event.target
        : document.activeElement
    const editing =
      (target instanceof HTMLElement && target.isContentEditable) ||
      target?.closest('input, textarea, select')
    if (key === 'a') {
      if (editing || target?.closest(selectable)) return
      const anchor = window.getSelection()?.anchorNode
      const content = anchor instanceof Element ? anchor : anchor?.parentElement
      if (
        document.activeElement !== document.body ||
        !content?.closest(selectable)
      )
        event.preventDefault()
      return
    }
    const blocked = document.querySelector(
      '[role="alertdialog"], [aria-modal="true"]',
    )
    if (key === 'r') {
      event.preventDefault()
      if (!blocked && !event.repeat) refresh?.()
      return
    }
    if (blocked || editing) return
    const action = key === ',' ? openSettings : focusSearch
    if (!action) return
    event.preventDefault()
    if (!event.repeat) action()
  })

  useEffect(() => {
    const listener = (event: KeyboardEvent) => handleKey(event)
    window.addEventListener('keydown', listener)
    return () => window.removeEventListener('keydown', listener)
  }, [])
}
