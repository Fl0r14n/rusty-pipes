import { useSyncExternalStore } from 'react'

const NONE: readonly number[] = []

let held: Record<string, readonly number[]> = {}
const listeners = new Set<() => void>()

/** Notes change many times a second, so a keyboard is only drawn again for its own. */
export const setHeldNotes = (notes: Record<string, number[]>) => {
  const next: typeof held = {}
  for (const [channel, keys] of Object.entries(notes)) {
    const old = held[channel]
    next[channel] = old?.join() === keys.join() ? old : keys
  }
  held = next
  listeners.forEach(listener => listener())
}

export const heldNotesOf = (channel: number) => held[channel] ?? NONE

export const useHeldNotes = (channel: number) =>
  useSyncExternalStore(
    listener => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    () => heldNotesOf(channel)
  )
