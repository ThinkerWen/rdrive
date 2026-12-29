import { useSyncExternalStore } from 'react'
import chinese from './messages/zh-CN.json'
import english from './messages/en.json'

export type Locale = 'zh-CN' | 'en'
export type MessageKey = keyof typeof chinese

export function isMessageKey(value: string): value is MessageKey {
  return Object.prototype.hasOwnProperty.call(chinese, value)
}

type MissingInEnglish = Exclude<MessageKey, keyof typeof english>
type UnexpectedInEnglish = Exclude<keyof typeof english, MessageKey>
const catalogsMatch: [MissingInEnglish, UnexpectedInEnglish] extends [never, never] ? true : never = true
void catalogsMatch

const STORAGE_KEY = 'rdrive-locale'
const listeners = new Set<() => void>()

function storedLocale(): Locale {
  try {
    return localStorage.getItem(STORAGE_KEY) === 'en' ? 'en' : 'zh-CN'
  } catch {
    return 'zh-CN'
  }
}

let locale: Locale = storedLocale()

function syncDocumentLanguage() {
  document.documentElement.lang = locale
}

syncDocumentLanguage()

export function currentLocale(): Locale {
  return locale
}

export function subscribeLocale(listener: () => void) {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export function useLocale(): Locale {
  return useSyncExternalStore(subscribeLocale, currentLocale, currentLocale)
}

export function setLocale(next: Locale) {
  if (next === locale) return
  locale = next
  try {
    localStorage.setItem(STORAGE_KEY, next)
  } catch {
    // The choice still applies for the current browser session.
  }
  syncDocumentLanguage()
  listeners.forEach((listener) => listener())
}

const catalogs: Record<Locale, Record<MessageKey, string>> = {
  'zh-CN': chinese,
  en: english as Record<MessageKey, string>,
}

function interpolate(template: string, values?: readonly unknown[]) {
  if (!values) return template
  return template.replace(/\{(\d+)\}/g, (match, index) => (
    Number(index) < values.length ? String(values[Number(index)]) : match
  ))
}

export function t(key: MessageKey, values?: readonly unknown[]): string {
  let template = catalogs[locale][key] ?? key
  const count = values?.[0]
  if (typeof count === 'number' && template.includes('|')) {
    const forms = template.split('|')
    template = count === 1 ? forms[0] : forms[1] ?? forms[0]
  }
  return interpolate(template, values)
}

export function useT() {
  useLocale()
  return t
}
