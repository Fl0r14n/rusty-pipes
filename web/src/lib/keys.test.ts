/// <reference types="bun" />
import { describe, expect, it } from 'bun:test'
import { arrangeKeyboards, listKeys } from './keys'
import { heldNotesOf, setHeldNotes } from './notes'

describe('listKeys', () => {
  it('puts the naturals side by side and the sharps between them', () => {
    const { keys, width } = listKeys(36, 12)
    expect(width).toBe(7)
    expect(keys.filter(key => key.isSharp).map(key => key.position)).toEqual([1, 2, 4, 5, 6])
    expect(keys.filter(key => !key.isSharp).map(key => key.position)).toEqual([0, 1, 2, 3, 4, 5, 6])
  })

  it('stops at the last MIDI note and leaves room for a sharp at the end', () => {
    expect(listKeys(120, 30).keys.at(-1)?.note).toBe(127)
    expect(listKeys(36, 2).width).toBe(1.5)
    expect(listKeys(36, 0)).toEqual({ keys: [], width: 0 })
  })
})

describe('setHeldNotes', () => {
  it('keeps the notes of a keyboard that did not change', () => {
    setHeldNotes({ 0: [36], 1: [60, 64] })
    const pedal = heldNotesOf(0)
    setHeldNotes({ 0: [36], 1: [60] })
    expect(heldNotesOf(0)).toBe(pedal)
    expect(heldNotesOf(1)).toEqual([60])
    setHeldNotes({})
    expect(heldNotesOf(1)).toEqual([])
  })
})

describe('arrangeKeyboards', () => {
  it('puts the highest manual on top and the pedalboard at the bottom', () => {
    const keyboards = [0, 2, 1, 3].map((channel, place) => ({
      channel,
      place: channel === 0 ? null : place,
      is_pedal: channel === 0
    }))
    const { manuals, pedalboards } = arrangeKeyboards(keyboards)
    expect([...manuals, ...pedalboards].map(({ channel }) => channel)).toEqual([3, 1, 2, 0])
  })
})
