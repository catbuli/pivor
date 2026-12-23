import { api } from '@/api'
import {
  createContext,
  useContext,
  useLayoutEffect,
  useSyncExternalStore,
  type ReactNode,
} from 'react'
import {
  getLocale,
  setLocale,
  subscribeLocale,
  translate,
  type Locale,
} from './locale'

const LocaleContext = createContext<Locale | null>(null)

export function I18nProvider({ children }: { children: ReactNode }) {
  const locale = useSyncExternalStore(subscribeLocale, getLocale, getLocale)
  useLayoutEffect(() => {
    document.documentElement.lang = locale
    void api.setDesktopLocale(locale).catch(console.error)
  }, [locale])

  return (
    <LocaleContext.Provider value={locale}>{children}</LocaleContext.Provider>
  )
}

export function useI18n() {
  const locale = useContext(LocaleContext)
  if (!locale) throw new Error('I18nProvider is not mounted')
  return { locale, setLocale, t: translate }
}
