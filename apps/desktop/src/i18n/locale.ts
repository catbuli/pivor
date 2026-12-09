import en from './locales/en.json' with { type: 'json' }
import zhCN from './locales/zh-CN.json' with { type: 'json' }

type Messages = typeof en
export type MessageKey = keyof Messages
type Params = Record<string, string | number>
export type Translate = (key: MessageKey, params?: Params) => string

function defineLocale<Dictionary extends Messages>(
  messages: Dictionary & Record<Exclude<keyof Dictionary, MessageKey>, never>,
): Messages {
  return messages
}

const dictionaries = { en, 'zh-CN': defineLocale(zhCN) }
export type Locale = keyof typeof dictionaries

export const locales = (Object.keys(dictionaries) as Locale[]).map((id) => ({
  id,
  label: dictionaries[id]['language.name'],
}))

const storageKey = 'pivor.locale'

export function isLocale(value: string | null): value is Locale {
  return value !== null && Object.hasOwn(dictionaries, value)
}

function initialLocale(): Locale {
  try {
    const saved = globalThis.localStorage?.getItem(storageKey) ?? null
    if (isLocale(saved)) return saved
  } catch {}
  return globalThis.navigator?.language.toLowerCase().startsWith('zh')
    ? 'zh-CN'
    : 'en'
}

let locale = initialLocale()
const listeners = new Set<() => void>()

export function getLocale() {
  return locale
}

export function subscribeLocale(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function setLocale(next: Locale) {
  if (next === locale) return
  locale = next
  try {
    globalThis.localStorage?.setItem(storageKey, next)
  } catch {}
  for (const listener of listeners) listener()
}

export const translate: Translate = (key, params) => {
  const message = dictionaries[locale][key]
  if (!params) return message
  return message.replace(/\{\{(\w+)\}\}/g, (placeholder, name: string) => {
    if (!Object.hasOwn(params, name)) return placeholder
    const value = params[name]
    return typeof value === 'number' ? value.toLocaleString(locale) : value
  })
}
