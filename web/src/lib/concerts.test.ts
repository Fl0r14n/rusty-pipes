import { describe, expect, it } from 'bun:test'
import type { Concerts } from './api'
import { addSections, findCurrent, listSteps, moveItem, parseNumbers } from './concerts'

const bach = {
  id: 1,
  name: 'Bach',
  sections: [
    { id: 11, name: 'A', number: 100 },
    { id: 12, name: 'B', number: 101 }
  ]
}
const franck = { id: 2, name: 'Franck', sections: [{ id: 13, name: 'A', number: 150 }] }
const speech = { id: 3, name: 'Speech', sections: [] }
const concerts: Concerts = {
  pieces: [bach, franck, speech],
  concerts: [{ id: 7, name: 'Easter', program: [1, 3, 2, 1].map((piece, i) => ({ id: 20 + i, piece })) }],
  place: { concert: 7, entry: 20, section: 12 },
  is_waiting: false
}

describe('concerts', () => {
  it('a program goes from piece to piece, also through one that is in it twice', () => {
    expect(listSteps(concerts, 7).map(({ section }) => section.number)).toEqual([100, 101, 150, 100, 101])
    expect(listSteps(concerts, 8)).toEqual([])
  })

  it('knows the sections around the current one', () => {
    const found = findCurrent(concerts)
    expect(found?.current?.section.number).toBe(101)
    expect(found?.previous?.section.number).toBe(100)
    expect(found?.next?.piece.name).toBe('Franck')
    expect(findCurrent({ ...concerts, place: null })).toBeUndefined()
    expect(findCurrent({ ...concerts, place: { concert: 7, entry: 23, section: 12 } })?.next).toBeUndefined()
  })

  it('has no current section after that was removed, only a next one', () => {
    const found = findCurrent({ ...concerts, is_waiting: true })
    expect(found?.current).toBeUndefined()
    expect(found?.previous?.section.number).toBe(100)
    expect(found?.next?.section.number).toBe(101)
  })

  it('reads single numbers, lists and ranges', () => {
    expect(parseNumbers('123')).toEqual([123])
    expect(parseNumbers('100 – 102, 100')).toEqual([100, 101, 102, 100])
    expect(parseNumbers('7 8')).toEqual([7, 8])
    for (const wrong of ['', 'abc', '107-100', '1000', '1-2-3', '-5']) expect(parseNumbers(wrong)).toBeUndefined()
  })

  it('names sections by letters and gives one that returns the same name', () => {
    expect(addSections([], [100, 101, 100, 102]).map(({ name }) => name)).toEqual(['A', 'B', 'A', 'C'])
    expect(addSections([{ id: 1, name: 'bar 88', number: 5 }], [5, 6]).map(({ name }) => name)).toEqual(['bar 88', 'bar 88', 'A'])
    const many = addSections(
      [],
      Array.from({ length: 28 }, (_, i) => i)
    )
    expect(many.slice(-3).map(({ name }) => name)).toEqual(['Z', 'AA', 'AB'])
  })

  it('moves an item to another place', () => {
    expect(moveItem(['a', 'b', 'c'], 0, 2)).toEqual(['b', 'c', 'a'])
    expect(moveItem(['a', 'b', 'c'], 2, 0)).toEqual(['c', 'a', 'b'])
  })
})
