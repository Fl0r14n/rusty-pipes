import type { Translations } from './api'

let strings: Record<string, string> = {}

export const setTranslations = (translations: Translations) => {
  strings = translations.strings
  if (typeof document !== 'undefined') document.documentElement.lang = translations.locale
}

export const t = (key: string, params: Record<string, string | number> = {}) => {
  return (strings[key] ?? key).replace(/%\{(\w+)\}/g, (placeholder, name) => String(params[name] ?? placeholder))
}
