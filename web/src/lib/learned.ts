import type { Control, LearnedControl } from './api'

export const isSameControl = (a: Control, b: Control) => {
  if (a.kind === 'stop') return b.kind === 'stop' && a.index === b.index && a.channel === b.channel
  if (a.kind === 'tremulant') return b.kind === 'tremulant' && a.id === b.id
  if (b.kind !== 'button' || a.button.kind !== b.button.kind) return false
  const other = new Map(Object.entries(b.button))
  return Object.entries(a.button).every(([name, value]) => other.get(name) === value)
}

export const findLearned = (learned: LearnedControl[], control: Control) => learned.find(other => isSameControl(other.control, control))

/** Letters have the same name with and without Shift or Caps Lock */
export const nameOfKey = (key: string) => (key.length === 1 ? key.toUpperCase() : key)
