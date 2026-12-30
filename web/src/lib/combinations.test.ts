import { describe, expect, it } from 'bun:test'
import { buttonOfKey } from './combinations'

const press = (key: string, code = '') => buttonOfKey({ key, code })

describe('buttonOfKey', () => {
  it('types digits', () => expect(press('7')).toEqual({ kind: 'digit', digit: 7 }))
  it('clears with the key beside the zero in every language', () => {
    for (const key of [',', '.', 'Delete']) expect(press(key, 'NumpadDecimal')).toEqual({ kind: 'cancel' })
    expect(press('Delete', 'Delete')).toEqual({ kind: 'cancel' })
  })
  it('leaves letters and other keys alone', () => {
    for (const key of ['s', 'c', '.', ',', 'Tab', 'Enter', ' ', 'F5']) expect(press(key)).toBeUndefined()
  })
})
