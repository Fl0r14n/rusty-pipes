import type { MidiDevice, Stop } from './api'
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

export const groupStops = (stops: Stop[]) => {
  const speaking = stops.filter(stop => !stop.is_key_noise)
  const keyNoises = stops.filter(stop => stop.is_key_noise)
  // Map.groupBy is missing on older tablets
  const byDivision = new Map<string, Stop[]>()
  for (const stop of speaking) {
    const name = divisionName(stop.division)
    byDivision.set(name, [...(byDivision.get(name) ?? []), stop])
  }
  const groups = [...byDivision].map(([name, stops]) => ({ name, stops }))
  return keyNoises.length > 0 ? [...groups, { name: t('key_noise_heading'), stops: keyNoises }] : groups
}

export const isStopOn = ({ active_channels, channel }: Stop) =>
  channel === null ? active_channels.length > 0 : active_channels.includes(channel)

export const describeOtherChannels = ({ active_channels, channel }: Stop) =>
  active_channels.every(active => active === channel) ? '' : active_channels.map(active => active + 1).join(', ')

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
