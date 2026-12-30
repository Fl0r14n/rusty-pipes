import { afterEach, describe, expect, it, spyOn } from 'bun:test'
import { api, type Enclosure, type Stop } from './api'
import { queryClient, setActiveChannels, setEnclosurePosition } from './queries'

const stop = (active_channels: number[]): Stop => ({
  index: 3,
  name: 'Principal',
  active_channels,
  division: 'HW',
  channel: 1,
  keyboard: null,
  is_key_noise: false
})

const activeChannels = () => queryClient.getQueryData<Stop[]>(['stops'])?.[0]?.active_channels

describe('a change of the stops', () => {
  afterEach(() => queryClient.clear())

  it('is shown at once', async () => {
    queryClient.setQueryData(['stops'], [stop([])])
    await setActiveChannels({ 3: [1] })
    expect(activeChannels()).toEqual([1])
    await setActiveChannels({})
    expect(activeChannels()).toEqual([])
  })

  it('counts more than the older answer of a running request', async () => {
    const answer = Promise.withResolvers<Stop[]>()
    using _ = spyOn(api, 'stops').mockReturnValue(answer.promise)
    void queryClient.prefetchQuery({ queryKey: ['stops'], queryFn: api.stops })
    const changed = setActiveChannels({ 3: [1] })
    answer.resolve([stop([])])
    await changed
    expect(activeChannels()).toEqual([1])
  })
})

describe('a move of a swell pedal', () => {
  afterEach(() => queryClient.clear())

  it('does not discard the answer of a running request', async () => {
    const pedal: Enclosure = {
      id: '1',
      label: 'Swell pedal',
      name: 'Box',
      position: 127,
      channels: [2],
      input: null,
      is_added: false,
      steps: [],
      place: 0
    }
    queryClient.setQueryData(['enclosures'], [pedal])
    const answer = Promise.withResolvers<Enclosure[]>()
    using _ = spyOn(api, 'enclosures').mockReturnValue(answer.promise)
    void queryClient.invalidateQueries({ queryKey: ['enclosures'] })
    void queryClient.fetchQuery({ queryKey: ['enclosures'], queryFn: api.enclosures })
    const moved = setEnclosurePosition('1', 40)
    answer.resolve([{ ...pedal, input: 'Piano, CC 11' }])
    await moved
    expect(queryClient.getQueryData<Enclosure[]>(['enclosures'])).toEqual([{ ...pedal, input: 'Piano, CC 11', position: 40 }])
  })
})
