import { describe, expect, it } from 'bun:test'
import type { Enclosure } from './api'
import { describePosition, findStep, listPlayed, stopKey, toPosition } from './crescendo'

const crescendo = {
  step_count: 3,
  is_default: null,
  stops: [
    { index: 0, channel: null, steps: [1, 2, 3] },
    { index: 0, channel: 4, steps: [3] },
    { index: 7, channel: null, steps: [2] }
  ],
  couplers: [{ id: '1', steps: [3] }]
}
const at = (position: number) => [{ crescendo, position } as unknown as Enclosure]

describe('a crescendo pedal', () => {
  it('says how far a swell pedal is open', () => expect(describePosition({ crescendo: null }, 64)).toBe('50%'))

  it('counts its steps as the server does', () => {
    expect([0, 1, 42, 43, 84, 85, 127].map(position => findStep(crescendo, position))).toEqual([0, 1, 1, 2, 2, 3, 3])
    expect(describePosition({ crescendo }, 43)).toBe('2 / 3')
  })

  it('has a position for every step', () => {
    for (const step_count of [1, 3, 10, 31, 32]) {
      for (let step = 0; step <= step_count; step++) expect(findStep({ step_count }, toPosition({ step_count }, step))).toBe(step)
    }
  })

  it('plays the stops and couplers of its step', () => {
    expect([...listPlayed(at(0)).stops]).toEqual([])
    expect([...listPlayed(at(50)).stops]).toEqual([stopKey(0, null), stopKey(7, null)])
    expect([...listPlayed(at(127)).stops]).toEqual([stopKey(0, null), stopKey(0, 4)])
    expect([...listPlayed(at(127)).couplers]).toEqual(['1'])
  })
})
