import { beforeAll, describe, expect, it } from 'bun:test'
import type { Coupler, Keyboard, MidiDevice } from './api'
import { describeMapping, describeRecording, formatFileSize, isStopOn, listColumns, listDivisions, stopName, titleOf } from './format'
import { findLanguage, setTranslations, t } from './i18n'

const languages = ['en', 'de', 'pt-BR'].map(code => ({ code, native_name: code, flag: '' }))

beforeAll(() =>
  setTranslations({
    locale: 'en',
    languages,
    strings: {
      default_division_heading: 'Stops',
      key_noise_heading: 'Key noises',
      config_midi_summary_simple_fmt: 'All to %{num}',
      config_midi_summary_complex_fmt: 'Mapped: %{notes}',
      config_midi_summary_complex_default: 'Unchanged'
    }
  })
)

const stop = (name: string, division = '', is_key_noise = false) => ({
  index: 0,
  name,
  division,
  channel: 1,
  keyboard: null as string | null,
  is_key_noise,
  column: null,
  active_channels: [] as number[]
})

describe('stops', () => {
  it('stops and couplers are grouped by the keyboard that they belong to', () => {
    const coupler = (id: string, keyboard: string): Coupler => ({ id, label: '+ Swell', name: id, channel: 1, keyboard, active: false })
    const divisions = listDivisions(
      [{ ...stop('Bourdon', 'SW'), keyboard: 'Schwellwerk' }, stop('Keys', 'HW', true)],
      [coupler('1', 'Schwellwerk'), coupler('2', 'Solowerk'), coupler('3', 'Solowerk')]
    )
    expect(divisions.map(({ name, stops, couplers }) => [name, stops.length, couplers.length])).toEqual([
      ['Schwellwerk', 1, 1],
      ['Solowerk', 0, 2],
      ['Key noises', 1, 0]
    ])
  })

  it('a stop is only on if its own keyboard plays it', () => {
    expect(isStopOn({ ...stop('Principal'), active_channels: [0] }, [])).toBe(false)
    expect(isStopOn({ ...stop('Principal'), active_channels: [0, 1] }, [])).toBe(true)
    expect(isStopOn({ ...stop('Principal'), channel: null, active_channels: [0] }, [])).toBe(true)
  })

  it('an added manual does not switch a stop without a keyboard on', () => {
    const added = [{ channel: 4, is_added: true } as Keyboard]
    expect(isStopOn({ ...stop('Principal'), channel: null, active_channels: [4] }, added)).toBe(false)
    expect(isStopOn({ ...stop('Principal'), channel: null, active_channels: [1, 4] }, added)).toBe(true)
  })

  it('the division is removed from the name', () => {
    expect(stopName(stop("HW Principal 8'", 'HW'))).toBe("Principal 8'")
    expect(stopName(stop("P. Subbass 16'", 'P'))).toBe("Subbass 16'")
    expect(stopName(stop("Principal 8'", 'P'))).toBe("Principal 8'")
    expect(stopName(stop("Gedackt 8'"))).toBe("Gedackt 8'")
  })

  it('puts added manuals with their picked stops where the player has placed them', () => {
    const stops = ['Subbass', 'Principal', 'Keys'].map((name, index) => ({ ...stop(name, 'HW', name === 'Keys'), index }))
    const own = { name: 'HW', channel: 1, place: 1, is_added: false, picked_stops: [] as number[] } as Keyboard
    const added = { ...own, name: 'Manual 4', channel: 4, place: 0, is_added: true, picked_stops: [1] }
    const ofHW = stops.map(other => ({ ...other, keyboard: 'HW' }))
    const divisions = listDivisions(ofHW, [], [own, added])
    expect(divisions.map(({ stops: group }) => group.map(({ name }) => name))).toEqual([['Principal'], ['Subbass', 'Principal'], ['Keys']])
    expect(divisions[0]?.added).toBe(added)
    expect(listDivisions(ofHW, [], [own, { ...added, place: 2 }])[1]?.name).toBe('Manual 4')
  })

  it('key noises come last in a group of their own', () => {
    const groups = listDivisions([stop('Keys', 'HW', true), stop('Principal', 'HW'), stop('Bell'), stop('Octave', 'HW')], [])
    expect(groups.map(({ name, stops }) => [name, stops.length])).toEqual([
      ['Hauptwerk (HW)', 2],
      ['Stops', 1],
      ['Key noises', 1]
    ])
  })
})

it('the mapping of a device is described with channels from 1', () => {
  const device: MidiDevice = {
    name: 'Piano',
    enabled: true,
    mapping_mode: 'Simple',
    simple_target_channel: 1,
    complex_mapping: [0, 1, 2]
  }
  expect(describeMapping(device)).toBe('All to 2')
  expect(describeMapping({ ...device, mapping_mode: 'Complex' })).toBe('Unchanged')
  expect(describeMapping({ ...device, mapping_mode: 'Complex', complex_mapping: [3, 1, 0] })).toBe('Mapped: 1→4, 3→1')
})

it('file sizes are readable', () => {
  expect(formatFileSize(512)).toBe('512 B')
  expect(formatFileSize(1536)).toBe('1.5 KB')
  expect(formatFileSize(3 * 1024 ** 3)).toBe('3.00 GB')
})

describe('translations', () => {
  it('unknown keys and placeholders stay visible', () => {
    expect(t('missing_key')).toBe('missing_key')
    expect(t('config_midi_summary_simple_fmt')).toBe('All to %{num}')
  })

  it('a system locale finds its language', () => {
    const find = (locale: string) => findLanguage({ locale, languages, strings: {} })
    expect(find('de-DE')).toBe('de')
    expect(find('pt-br')).toBe('pt-BR')
    expect(find('xx')).toBeUndefined()
  })
})

describe('recordings', () => {
  const ours = {
    name: 'St_Anna_2026-12-30_10-55-50_virtual.mid',
    title: null,
    path: '',
    kind: 'midi',
    size: 9,
    modified: 0,
    duration: 65
  } as const
  it('shows the title of the user first', () => expect(titleOf({ ...ours, title: 'Prelude' })).toBe('Prelude'))
  it('says that a recording has no title', () => expect(titleOf(ours)).toBe(t('recording_untitled')))
  it('uses the names of other files', () => expect(titleOf({ name: 'My evening.wav', title: null })).toBe('My evening'))
  it('tells the kind, length and organ', () => {
    expect(describeRecording(ours)).toBe('MIDI · 1:05 · St_Anna')
    expect(describeRecording({ ...ours, name: 'My evening.mid' })).toBe('MIDI · 1:05')
    expect(describeRecording({ ...ours, name: 'St. Anna.flac', kind: 'audio' })).toMatch(/^FLAC, .* · 1:05$/)
  })
})

describe('listColumns', () => {
  const at = (name: string, column: number | null) => ({ ...stop(name), column })
  const names = (stops: ReturnType<typeof at>[]) => listColumns(stops).map(column => column.map(({ name }) => name))

  it('puts the column next to the player first and keeps the order inside', () =>
    expect(names([at('Praestant', 1), at('Trompete', 2), at('Holzflöte', 0), at('Noise', null), at('Octave', 1)])).toEqual([
      ['Holzflöte'],
      ['Praestant', 'Octave'],
      ['Trompete'],
      ['Noise']
    ]))

  it('leaves the stops as they are without positions', () => expect(names([at('B', null), at('A', null)])).toEqual([['B', 'A']]))
})
