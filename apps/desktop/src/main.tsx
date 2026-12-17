import React from 'react'
import { createRoot } from 'react-dom/client'
import { isTauri } from '@tauri-apps/api/core'
import { App } from './App'
import { I18nProvider } from '@/i18n'
import { ToastProvider } from '@/lib/use-toast'
import { TooltipProvider } from '@/ui/components/tooltip'
import '@/lib/theme'
import './tailwind.css'

const updateWindowFocus = () => {
  document.documentElement.dataset.windowFocused =
    document.hasFocus() && document.visibilityState === 'visible'
      ? 'true'
      : 'false'
}

updateWindowFocus()
window.addEventListener('focus', updateWindowFocus)
window.addEventListener('blur', updateWindowFocus)
document.addEventListener('visibilitychange', updateWindowFocus)

if (import.meta.hot) {
  import.meta.hot.dispose(() => {
    window.removeEventListener('focus', updateWindowFocus)
    window.removeEventListener('blur', updateWindowFocus)
    document.removeEventListener('visibilitychange', updateWindowFocus)
  })
}

if (isTauri() && navigator.userAgent.includes('Macintosh')) {
  document.documentElement.dataset.windowStyle = 'overlay'
}

createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <I18nProvider>
      <ToastProvider>
        <TooltipProvider delayDuration={250} skipDelayDuration={150}>
          <App />
        </TooltipProvider>
      </ToastProvider>
    </I18nProvider>
  </React.StrictMode>,
)
