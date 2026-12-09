import { isTauri } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { useSyncExternalStore } from 'react'

export type Theme = 'system' | 'light' | 'dark'

const storageKey = 'pivor.theme'
const system = window.matchMedia('(prefers-color-scheme: dark)')
const listeners = new Set<() => void>()

function initialTheme(): Theme {
  try {
    const saved = localStorage.getItem(storageKey)
    if (saved === 'light' || saved === 'dark') return saved
  } catch {}
  return 'system'
}

let theme = initialTheme()

function resolvedTheme() {
  return theme === 'system' ? (system.matches ? 'dark' : 'light') : theme
}

function applyTheme() {
  document.documentElement.dataset.theme = resolvedTheme()
  if (isTauri())
    void getCurrentWindow()
      .setTheme(theme === 'system' ? null : theme)
      .catch(console.error)
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function setTheme(next: Theme) {
  if (theme === next) return
  theme = next
  try {
    localStorage.setItem(storageKey, next)
  } catch {}
  const update = () => {
    applyTheme()
    for (const listener of listeners) listener()
  }
  if (
    typeof document.startViewTransition === 'function' &&
    resolvedTheme() !== document.documentElement.dataset.theme &&
    !window.matchMedia('(prefers-reduced-motion: reduce)').matches
  ) {
    document.startViewTransition(update)
  } else {
    update()
  }
}

export function useTheme() {
  return { theme: useSyncExternalStore(subscribe, () => theme), setTheme }
}

applyTheme()
system.addEventListener('change', applyTheme)

if (import.meta.hot)
  import.meta.hot.dispose(() =>
    system.removeEventListener('change', applyTheme),
  )
