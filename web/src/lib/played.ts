import { sendCommand } from './connection'

/** The server releases the keys of a page that is silent for three seconds */
const REPEAT_MS = 1000

const playedNotes = new Map<number, number[]>()
let timer: Timer | undefined

const send = () => {
  const keys = [...playedNotes].flatMap(([channel, notes]) => notes.map((note): [number, number] => [channel, note]))
  sendCommand({ type: 'SetKeys', keys })
  clearTimeout(timer)
  if (keys.length > 0) timer = setTimeout(send, REPEAT_MS)
}

/** Holds these keys of a keyboard and releases all others of it */
export const setPlayedNotes = (channel: number, notes: number[]) => {
  playedNotes.set(channel, notes)
  send()
}

export const releasePlayedNotes = (channel: number) => {
  if (playedNotes.get(channel)?.length) setPlayedNotes(channel, [])
}
