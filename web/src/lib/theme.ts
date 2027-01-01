import { useSyncExternalStore } from 'react'

export const THEMES = ['system', 'light', 'dark'] as const
export type Theme = (typeof THEMES)[number]

const KEY = 'theme'
const systemDark = matchMedia('(prefers-color-scheme: dark)')
const listeners = new Set<() => void>()

const readTheme = (): Theme => THEMES.find(theme => theme === localStorage.getItem(KEY)) ?? 'system'
const isDark = () => {
  const theme = readTheme()
  return theme === 'system' ? systemDark.matches : theme === 'dark'
}

const apply = () => {
  document.documentElement.classList.toggle('dark', isDark())
  const card = getComputedStyle(document.documentElement).getPropertyValue('--card')
  document.querySelector('meta[name=theme-color]')?.setAttribute('content', card)
  for (const listener of listeners) listener()
}

export const watchTheme = () => {
  apply()
  systemDark.addEventListener('change', apply)
  // Changed in another tab
  window.addEventListener('storage', apply)
}

export const changeTheme = (theme: Theme) => {
  localStorage.setItem(KEY, theme)
  apply()
}

const subscribe = (listener: () => void) => {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export const useTheme = () => useSyncExternalStore(subscribe, readTheme)
export const useIsDark = () => useSyncExternalStore(subscribe, isDark)
