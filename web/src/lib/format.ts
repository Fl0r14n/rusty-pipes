import type { Coupler, Keyboard, MidiDevice, Piece, Recording, Stop } from './api'
import { t } from './i18n'

const DIVISION_NAMES: Record<string, string> = {
  HW: 'Hauptwerk',
  SW: 'Swell',
  Pos: 'Positiv',
  BW: 'Brustwerk',
  OW: 'Oberwerk',
  So: 'Solo',
  P: 'Pedal',
  Ped: 'Pedal',
  GO: "Grand'Organo",
  PT: 'Positivo Tergale',
  Gt: 'Great',
  Ch: 'Choir'
}

const divisionName = (id: string) => {
  if (!id) return t('default_division_heading')
  return DIVISION_NAMES[id] ? `${DIVISION_NAMES[id]} (${id})` : id
}

export const stopName = ({ name, division }: Stop) => {
  if (!division || !name.trimStart().startsWith(division)) return name
  const rest = name.trimStart().slice(division.length)
  return /^[\s.:]/.test(rest) ? rest.replace(/^[\s.:]+/, '') : name
}

export interface Division {
  name: string
  stops: Stop[]
  couplers: Coupler[]
  /** Set if the player has added it and picked its stops */
  added?: Keyboard
}

/** The stops of a keyboard as they stand together on the console, or all in one if the organ definition doesn't place them */
export const listColumns = (stops: Stop[]) => {
  const columns = new Map<number, Stop[]>()
  for (const stop of stops) {
    const column = stop.column ?? Infinity
    columns.set(column, [...(columns.get(column) ?? []), stop])
  }
  return [...columns].toSorted(([a], [b]) => (a < b ? -1 : 1)).map(([, column]) => column)
}

/** Groups the stops and couplers by the keyboard that they belong to, the pedal first and then from the lowest manual up */
export const listDivisions = (stops: Stop[], couplers: Coupler[], keyboards: Keyboard[] = []) => {
  // Map.groupBy is missing on older tablets
  const divisions = new Map<string, Division>()
  const divisionOf = (name: string) => {
    const division = divisions.get(name) ?? { name, stops: [], couplers: [] }
    divisions.set(name, division)
    return division
  }
  for (const stop of stops.filter(({ is_key_noise }) => !is_key_noise)) {
    divisionOf(stop.keyboard ?? divisionName(stop.division)).stops.push(stop)
  }
  for (const coupler of couplers) divisionOf(coupler.keyboard).couplers.push(coupler)
  const manuals: Division[] = keyboards
    .filter(({ is_added }) => is_added)
    .map(added => ({ name: added.name, stops: stops.filter(({ index }) => added.picked_stops.includes(index)), couplers: [], added }))
  const noises = stops.filter(({ is_key_noise }) => is_key_noise)
  const noise: Division[] = noises.length > 0 ? [{ name: t('key_noise_heading'), stops: noises, couplers: [] }] : []
  const placeOf = ({ name, added }: Division) => {
    const keyboard = added ?? keyboards.find(other => !other.is_added && other.name === name)
    return keyboard ? (keyboard.place ?? -1) : keyboards.length
  }
  return [...[...divisions.values(), ...manuals].toSorted((a, b) => placeOf(a) - placeOf(b)), ...noise]
}

export const formatNumber = (number: number) => String(number).padStart(3, '0')

export const describeSections = ({ sections }: Piece) =>
  sections.map(({ name, number }) => `${name} ${formatNumber(number)}`.trim()).join(' · ') || '—'

/** A stop without a known keyboard is played by any that wasn't added */
export const isStopOn = ({ active_channels, channel }: Stop, keyboards: Keyboard[]) => {
  if (channel !== null) return active_channels.includes(channel)
  const isAdded = (active: number) => keyboards.some(keyboard => keyboard.is_added && keyboard.channel === active)
  return active_channels.some(active => !isAdded(active))
}

export const formatFileSize = (bytes: number) => {
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 ** 2) return `${(bytes / 1024).toFixed(1)} KB`
  if (bytes < 1024 ** 3) return `${(bytes / 1024 ** 2).toFixed(1)} MB`
  return `${(bytes / 1024 ** 3).toFixed(2)} GB`
}

export const describeMapping = (device: MidiDevice) => {
  if (device.mapping_mode === 'Simple') {
    return t('config_midi_summary_simple_fmt', { num: device.simple_target_channel + 1 })
  }
  const changes = device.complex_mapping
    .map((target, channel) => (target === channel ? '' : `${channel + 1}→${target + 1}`))
    .filter(Boolean)
  return changes.length > 0 ? t('config_midi_summary_complex_fmt', { notes: changes.join(', ') }) : t('config_midi_summary_complex_default')
}

export const channelChoices = () =>
  Array.from({ length: 16 }, (_, channel) => ({
    value: channel,
    label: t('channel_fmt', { num: channel + 1 })
  }))

/** The position of a swell pedal that is pressed down */
export const OPEN = 127

export const formatTime = (seconds: number) => `${Math.floor(seconds / 60)}:${String(Math.floor(seconds % 60)).padStart(2, '0')}`

export const formatDate = (seconds: number) =>
  new Date(seconds * 1000).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' })

const OUR_NAME = /_\d{4}-\d\d-\d\d_\d\d-\d\d-\d\d(_virtual)?\.\w+$/

/** With the dot */
export const extensionOf = ({ name }: Pick<Recording, 'name'>) => name.slice(name.lastIndexOf('.'))

/** The name of the user, or else the name of a file that we didn't make */
export const titleOf = ({ name, title }: Pick<Recording, 'name' | 'title'>) =>
  title || (OUR_NAME.test(name) ? t('recording_untitled') : name.replace(/\.\w+$/, ''))

export const describeRecording = ({ name, kind, size, duration }: Recording) =>
  [
    kind === 'midi' ? 'MIDI' : `${extensionOf({ name }).slice(1).toUpperCase()}, ${formatFileSize(size)}`,
    duration !== null && formatTime(duration),
    OUR_NAME.test(name) && name.replace(OUR_NAME, '')
  ]
    .filter(Boolean)
    .join(' · ')
