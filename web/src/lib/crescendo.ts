import type { Crescendo, Enclosure } from './api'
import { OPEN } from './format'

/** Counted as on the server, 0 while the pedal is closed */
export const findStep = ({ step_count }: Pick<Crescendo, 'step_count'>, position: number) => Math.ceil((position * step_count) / OPEN)

/** Where the pedal has to stand for a step */
export const toPosition = ({ step_count }: Pick<Crescendo, 'step_count'>, step: number) => Math.floor((OPEN * step) / step_count)

export const describePosition = ({ crescendo }: Pick<Enclosure, 'crescendo'>, position: number) =>
  crescendo ? `${findStep(crescendo, position)} / ${crescendo.step_count}` : `${Math.round((position / OPEN) * 100)}%`

/** The channel is that of an added manual, or null for the own keyboard of the stop */
export const stopKey = (index: number, channel: number | null) => `${index} ${channel ?? ''}`

/** What the crescendo pedals play in their positions */
export const listPlayed = (enclosures: Enclosure[]) => {
  const stops = new Set<string>()
  const couplers = new Set<string>()
  for (const { crescendo, position } of enclosures) {
    if (!crescendo) continue
    const step = findStep(crescendo, position)
    for (const { index, channel, steps } of crescendo.stops) if (steps.includes(step)) stops.add(stopKey(index, channel))
    for (const { id, steps } of crescendo.couplers) if (steps.includes(step)) couplers.add(id)
  }
  return { stops, couplers }
}
