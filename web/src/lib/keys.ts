const SHARPS = [1, 3, 6, 8, 10]
const KEYS = 128

export interface Key {
  note: number
  isSharp: boolean
  /** Counted in naturals from the left */
  position: number
}

/** The colors of the desktop window */
const COLORS = ['#ff0000', '#ffa500', '#ffff00', '#00ff00', '#00ffff', '#0000ff', '#800080', '#ff00ff', '#ffc0cb', '#8b4513']

/** For what belongs to all keyboards */
export const SHARED_COLOR = 'var(--shared)'

export const colorOf = (channel: number | undefined) => COLORS[channel ?? -1] ?? '#b4b4b4'

export const listKeys = (firstNote: number, keyCount: number) => {
  const keys: Key[] = []
  let naturals = 0
  for (let note = firstNote; note < Math.min(firstNote + keyCount, KEYS); note++) {
    const isSharp = SHARPS.includes(note % 12)
    keys.push({ note, isSharp, position: naturals })
    if (!isSharp) naturals++
  }
  // A sharp lies over the edge of its natural, which may be missing at the right end
  return { keys, width: naturals + (keys.at(-1)?.isSharp ? 0.5 : 0) }
}

/** As on a console from top to bottom */
export const arrangeKeyboards = <T extends { place: number | null; is_pedal: boolean }>(keyboards: T[]) => ({
  manuals: keyboards.filter(({ is_pedal }) => !is_pedal).toSorted((a, b) => (b.place ?? 0) - (a.place ?? 0)),
  pedalboards: keyboards.filter(({ is_pedal }) => is_pedal)
})
