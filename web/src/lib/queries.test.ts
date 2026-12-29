import { afterEach, describe, expect, it, spyOn } from 'bun:test'
import { api, type Stop } from './api'
import { queryClient, setActiveChannels } from './queries'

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
