import { describe, expect, it } from 'bun:test'
import type { LearnedControl } from './api'
import { findLearned, nameOfKey } from './learned'

const learned: LearnedControl[] = [
  { control: { kind: 'stop', index: 3, channel: 1 }, events: ['Ch1 Note 36'], key: null },
  { control: { kind: 'button', button: { kind: 'divisional', keyboard: '001', number: 2 } }, events: [], key: 'F2' },
  { control: { kind: 'button', button: { kind: 'set' } }, events: [], key: 'Home' }
]

describe('findLearned', () => {
  it('finds a stop only for its own keyboard', () => {
    expect(findLearned(learned, { kind: 'stop', index: 3, channel: 1 })?.events).toEqual(['Ch1 Note 36'])
    expect(findLearned(learned, { kind: 'stop', index: 3, channel: 2 })).toBeUndefined()
  })

  it('tells the buttons of different keyboards apart', () => {
    const divisional = (keyboard: string) => findLearned(learned, { kind: 'button', button: { kind: 'divisional', keyboard, number: 2 } })
    expect(divisional('001')?.key).toBe('F2')
    expect(divisional('002')).toBeUndefined()
  })

  it('finds buttons without a number', () => {
    expect(findLearned(learned, { kind: 'button', button: { kind: 'set' } })?.key).toBe('Home')
    expect(findLearned(learned, { kind: 'button', button: { kind: 'next' } })).toBeUndefined()
  })
})

describe('nameOfKey', () => {
  it('ignores the case of letters', () => {
    expect(nameOfKey('q')).toBe('Q')
    expect(nameOfKey('PageUp')).toBe('PageUp')
  })
})
