import type { Concerts, Piece, PieceSection, Place } from './api'

export interface Step {
  place: Place
  piece: Piece
  section: PieceSection
}

const MAX_NUMBER = 999
const LETTERS = 26

export const findConcert = ({ concerts }: Concerts, id: number | undefined) => concerts.find(concert => concert.id === id)

/** All sections of a concert in the order in which they are played */
export const listSteps = (all: Concerts, concertId: number): Step[] =>
  (findConcert(all, concertId)?.program ?? []).flatMap(entry => {
    const piece = all.pieces.find(({ id }) => id === entry.piece)
    return piece?.sections.map(section => ({ place: { concert: concertId, entry: entry.id, section: section.id }, piece, section })) ?? []
  })

/** Where the running concert is. Without a current section if that was just removed. */
export const findCurrent = (all: Concerts) => {
  const { place, is_waiting } = all
  if (!place) return undefined
  const steps = listSteps(all, place.concert)
  const index = steps.findIndex(step => step.place.entry === place.entry && step.place.section === place.section)
  if (index < 0) return undefined
  return is_waiting
    ? { current: undefined, previous: steps[index - 1], next: steps[index] }
    : { current: steps[index], previous: steps[index - 1], next: steps[index + 1] }
}

/** "100-102, 100" are four numbers. Undefined if something else was typed. */
export const parseNumbers = (text: string) => {
  const numbers: number[] = []
  const parts = text
    .replaceAll(/\s*[-–—]\s*/g, '-')
    .split(/[\s,;]+/)
    .filter(Boolean)
  for (const part of parts) {
    const match = /^(\d{1,3})(?:-(\d{1,3}))?$/.exec(part)
    if (!match) return undefined
    const first = Number(match[1])
    const last = Number(match[2] ?? first)
    if (last < first || last > MAX_NUMBER) return undefined
    for (let number = first; number <= last; number++) numbers.push(number)
  }
  return numbers.length > 0 ? numbers : undefined
}

const toLetters = (index: number): string =>
  (index < LETTERS ? '' : toLetters(Math.floor(index / LETTERS) - 1)) + String.fromCodePoint(65 + (index % LETTERS))

/** Names new sections A, B, C. One that returns gets the same name again. */
export const addSections = (sections: PieceSection[], numbers: number[]) => {
  const all = [...sections]
  for (const number of numbers) {
    const same = all.find(section => section.number === number)
    const names = new Set(all.map(({ name }) => name))
    let index = 0
    while (names.has(toLetters(index))) index++
    all.push({ id: 0, name: same?.name ?? toLetters(index), number })
  }
  return all
}

export const moveItem = <T>(items: T[], from: number, to: number) => {
  const moved = items.slice(from, from + 1)
  return items.toSpliced(from, 1).toSpliced(to, 0, ...moved)
}
