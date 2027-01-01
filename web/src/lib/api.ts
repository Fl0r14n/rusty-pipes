export type Mode = 'idle' | 'config' | 'play'

export interface Stop {
  index: number
  name: string
  active_channels: number[]
  division: string
  channel: number | null
  keyboard: string | null
  is_key_noise: boolean
  /** Column of knobs on the console, among those of its keyboard */
  column: number | null
}

export interface Combination {
  number: number
  name: string
}

export interface Divisionals {
  /** ID of the keyboard */
  keyboard: string
  channel: number
  count: number
  saved: number[]
  current: number | null
  /** Since the current one was called or saved */
  is_changed: boolean
}

export interface Combinations {
  combinations: Combination[]
  divisionals: Divisionals[]
  current: number | null
  is_changed: boolean
  is_setting: boolean
  typed_digits: number[]
  /** Labels of the buttons, the first one calls number 1 */
  generals: string[]
}

export type ConsoleButton =
  | { kind: 'set' | 'previous' | 'next' | 'cancel' | 'backspace' }
  | { kind: 'digit'; digit: number }
  | { kind: 'number'; number: number }
  | { kind: 'divisional'; keyboard: string; number: number }
  | { kind: 'coupler'; id: string }

/** Something that a MIDI event or a key can switch or press */
export type Control =
  { kind: 'stop'; index: number; channel: number } | { kind: 'tremulant'; id: string } | { kind: 'button'; button: ConsoleButton }

export interface LearnedControl {
  control: Control
  /** Two if one switches it on and the other one off */
  events: string[]
  key: string | null
}

export type LearnedPart = 'events' | 'key'

export interface PieceSection {
  /** 0 for a new one */
  id: number
  name: string
  /** Of a combination, which can still be empty */
  number: number
}

export interface Piece {
  id: number
  name: string
  sections: PieceSection[]
}

/** Links a concert to a piece, which can be in the same program twice */
export interface ProgramEntry {
  /** 0 for a new one */
  id: number
  piece: number
}

export interface Concert {
  id: number
  name: string
  program: ProgramEntry[]
}

/** A section of a concert, by the IDs of the concert, the entry in its program and the section */
export interface Place {
  concert: number
  entry: number
  section: number
}

export interface Concerts {
  pieces: Piece[]
  concerts: Concert[]
  /** Of the running concert */
  place: Place | null
  /** The section that was played is gone, the next one is at the place */
  is_waiting: boolean
}

export interface Coupler {
  id: string
  label: string
  name: string
  channel: number
  keyboard: string
  active: boolean
}

/** What a crescendo pedal adds in its steps, which count from 1 */
export interface Crescendo {
  step_count: number
  /** The channel is that of an added manual, or null for the own keyboard of the stop */
  stops: { index: number; channel: number | null; steps: number[] }[]
  couplers: { id: string; steps: number[] }[]
  /** Whether these are the steps that the organ came with, or null if it has none for the pedal */
  is_default: boolean | null
}

export interface Enclosure {
  id: string
  label: string
  name: string
  position: number
  channels: number[]
  input: string | null
  /** Only for the crescendo pedals that the player has added */
  crescendo: Crescendo | null
  /** From left to right */
  place: number
}

export interface Tremulant {
  id: string
  name: string
  /** Null if it isn't known or there are several */
  keyboard: string | null
  active: boolean
}

export interface Keyboard {
  name: string
  is_pedal: boolean
  first_note: number
  key_count: number
  channel: number
  input_device: string | null
  input_channel: number | null
  /** By the player, after those of the organ */
  is_added: boolean
  /** Indices of the stops that an added one plays */
  picked_stops: number[]
  /** Among the manuals from below, null for the pedal */
  place: number | null
}

export interface PlayerProgress {
  is_playing: boolean
  position: number
  duration: number
}

export interface MidiFile extends PlayerProgress {
  name: string
  path: string
  channels: { channel: number; label: string; keyboard: number | null }[]
}

export interface OrganEntry {
  name: string
  path: string
  is_current: boolean
}

export type RecordingFormat = 'wav' | 'flac' | 'ogg'

export interface AudioSettings {
  gain: number
  polyphony: number
  reverb_mix: number
  active_reverb_index: number | null
  reverb_dir: string
  is_recording_midi: boolean
  is_recording_audio: boolean
  recording_format: RecordingFormat
  /** In milliseconds since 1970, by the clock of this device */
  recording_since: number | null
  microphones: Microphone[]
  /** Names such as 1+2 */
  output_pairs: string[]
}

/** Where the pipes were recorded, with a level from 0 to 127 */
export interface Microphone {
  id: string
  name: string
  level: number
  default_level: number
  /** Index in output_pairs */
  pair: number
}

export interface Recording {
  name: string
  title: string | null
  path: string
  kind: 'midi' | 'audio'
  size: number
  modified: number
  duration: number | null
}

export interface Reverb {
  index: number
  name: string
}

export interface MidiDevice {
  name: string
  enabled: boolean
  mapping_mode: 'Simple' | 'Complex'
  simple_target_channel: number
  complex_mapping: number[]
}

export interface AudioConfig {
  gain: number
  polyphony: number
  reverb_mix: number
  audio_buffer_frames: number
  max_ram_gb: number
  precache: boolean
  compress_precache: boolean
  convert_to_16bit: boolean
  original_tuning: boolean
}

export interface Config {
  settings: AudioConfig & {
    organ_file: string | null
    ir_file: string | null
    sample_rate: number
    output_channels: number
    midi_devices: MidiDevice[]
  }
  available_audio_devices: string[]
  selected_audio_device_name: string | null
  available_sample_rates: number[]
  available_output_counts: number[]
  available_ir_files: { name: string; path: string }[]
  system_midi_ports: { name: string }[]
  organ_library: { name: string; path: string }[]
}

export interface FileEntry {
  name: string
  path: string
  is_dir: boolean
  size: number | null
}

export interface Folder {
  current_path: string
  parent_path: string | null
  entries: FileEntry[]
  is_drives_view: boolean
}

export interface Translations {
  locale: string
  /** null if it follows the system */
  language: string | null
  strings: Record<string, string>
  languages: { code: string; native_name: string; flag: string }[]
}

export type LearnTarget = { target: 'keyboard'; channel: number } | { target: 'enclosure'; enclosure_id: string }

const request = async <T>(method: string, path: string, body?: unknown) => {
  const response = await fetch(path, {
    method,
    // The answers change when another organ is loaded
    cache: 'no-store',
    headers: body === undefined ? {} : { 'Content-Type': 'application/json' },
    body: body === undefined ? null : JSON.stringify(body)
  })
  if (!response.ok) {
    const text = await response.text().catch(() => '')
    throw new Error(`${method} ${path} → ${response.status} ${text}`)
  }
  const isJson = response.headers.get('content-type')?.includes('json')
  return (isJson ? response.json() : response.text()) as Promise<T>
}

const get = <T>(path: string) => request<T>('GET', path)
const post = (path: string, body?: unknown) => request<unknown>('POST', path, body)
const remove = (path: string, body?: unknown) => request<unknown>('DELETE', path, body)

export const api = {
  mode: () => get<{ mode: Mode }>('/mode'),
  translations: () => get<Translations>('/i18n'),

  organ: () => get<{ name: string }>('/organ'),
  organs: () => get<OrganEntry[]>('/organs'),
  loadOrgan: (path: string) => post('/organs/load', { path }),
  panic: () => post('/panic'),
  stops: () => get<Stop[]>('/stops'),
  setStop: (index: number, active: boolean) => post(`/stops/${index}`, { active }),
  setStopChannel: (index: number, channel: number, active: boolean) => post(`/stops/${index}/channels/${channel}`, { active }),
  combinations: () => get<Combinations>('/combinations'),
  pressButton: (button: ConsoleButton) => post('/buttons/press', button),
  setGeneralCount: (count: number) => post('/combinations/generals', { count }),
  setDivisionalCount: (keyboard: string, count: number) => post(`/combinations/divisionals/${encodeURIComponent(keyboard)}`, { count }),
  renameCombination: (number: number, name: string) => post(`/combinations/${number}`, { name }),
  deleteCombination: (number: number) => remove(`/combinations/${number}`),
  couplers: () => get<Coupler[]>('/couplers'),
  setCoupler: (id: string, active: boolean) => post(`/couplers/${encodeURIComponent(id)}`, { active }),
  enclosures: () => get<Enclosure[]>('/enclosures'),
  setEnclosure: (id: string, position: number) => post(`/enclosures/${encodeURIComponent(id)}`, { position }),
  addPedal: (name: string) => request<{ id: string }>('POST', '/pedals', { name }),
  changePedal: (id: string, change: { name?: string; step_count?: number }) => post(`/pedals/${encodeURIComponent(id)}`, change),
  changeStep: (id: string, step: number, change: ({ stop: number; channel?: number } | { coupler: string }) & { active: boolean }) =>
    post(`/pedals/${encodeURIComponent(id)}/steps/${step}`, change),
  takeStep: (id: string, step: number) => post(`/pedals/${encodeURIComponent(id)}/steps/${step}/take`),
  /** Measures the stops, which takes a moment */
  fillSteps: (id: string) => post(`/pedals/${encodeURIComponent(id)}/fill`),
  resetSteps: (id: string) => post(`/pedals/${encodeURIComponent(id)}/reset`),
  removePedal: (id: string) => remove(`/pedals/${encodeURIComponent(id)}`),
  /** From left to right, or none for the usual order */
  setPedalOrder: (ids: string[]) => post('/pedals/order', { ids }),
  clearEnclosureBinding: (id: string) => remove(`/midi-bindings/enclosure/${encodeURIComponent(id)}`),
  tremulants: () => get<Tremulant[]>('/tremulants'),
  setTremulant: (id: string, active: boolean) => post(`/tremulants/${encodeURIComponent(id)}`, { active }),
  keyboards: () => get<Keyboard[]>('/keyboards'),
  concerts: () => get<Concerts>('/concerts'),
  addPiece: (piece: Omit<Piece, 'id'>) => request<{ id: number }>('POST', '/pieces', piece),
  changePiece: (id: number, piece: Omit<Piece, 'id'>) => post(`/pieces/${id}`, piece),
  removePiece: (id: number) => remove(`/pieces/${id}`),
  addConcert: (name: string) => request<{ id: number }>('POST', '/concerts', { name }),
  changeConcert: ({ id, name, program }: Concert) => post(`/concerts/${id}`, { name, program }),
  removeConcert: (id: number) => remove(`/concerts/${id}`),
  startConcert: (id: number) => post(`/concerts/${id}/start`),
  goToSection: (place: Place) => post('/concert-place', place),
  endConcert: () => remove('/concert-place'),
  addManual: (name: string) => request<{ channel: number }>('POST', '/keyboards', { name }),
  changeManual: (channel: number, change: { name?: string; stops?: number[] }) => post(`/keyboards/${channel}`, change),
  /** From the lowest to the highest one, or none for the order of the organ */
  setManualOrder: (channels: number[]) => post('/keyboards/order', { channels }),
  removeManual: (channel: number) => remove(`/keyboards/${channel}`),
  midiFile: () => get<MidiFile | null>('/midi-file'),
  openMidiFile: (path: string) => post('/midi-file', { path }),
  closeMidiFile: () => post('/midi-file/close'),
  playMidiFile: () => post('/midi-file/play'),
  stopMidiFile: () => post('/midi-file/stop'),
  seekMidiFile: (position: number) => post('/midi-file/seek', { position }),
  skipMidiFile: (seconds: number) => post('/midi-file/skip', { seconds }),
  setMidiFileChannel: (channel: number, keyboard: number | null) => post(`/midi-file/channels/${channel}`, { keyboard }),
  audio: async (): Promise<AudioSettings> => {
    const { recording_secs, ...audio } = await get<Omit<AudioSettings, 'recording_since'> & { recording_secs: number | null }>(
      '/audio/settings'
    )
    return { ...audio, recording_since: recording_secs === null ? null : Date.now() - recording_secs * 1000 }
  },
  setGain: (value: number) => post('/audio/gain', { value }),
  changeMicrophone: (id: string, change: { level: number } | { pair: number }) =>
    post(`/audio/microphones/${encodeURIComponent(id)}`, change),
  resetMicrophones: () => post('/audio/microphones/reset'),
  testOutputs: (pair: number) => post(`/audio/outputs/${pair}/test`),
  setPolyphony: (value: number) => post('/audio/polyphony', { value }),
  reverbs: () => get<Reverb[]>('/audio/reverbs'),
  selectReverb: (index: number) => post('/audio/reverbs/select', { index }),
  setReverbMix: (mix: number) => post('/audio/reverbs/mix', { mix }),
  recordMidi: (active: boolean) => post('/record/midi', { active }),
  recordAudio: (active: boolean) => post('/record/audio', { active }),
  setRecordingFormat: (format: RecordingFormat) => post('/record/format', { format }),
  recordings: () => get<Recording[]>('/recordings'),
  recordingUrl: (name: string) => `/recordings/${encodeURIComponent(name)}`,
  renameRecording: (name: string, title: string) => post(`/recordings/${encodeURIComponent(name)}`, { title }),
  deleteRecording: (name: string) => remove(`/recordings/${encodeURIComponent(name)}`),
  startLearning: (target: LearnTarget) => request<{ target_name: string | null }>('POST', '/midi-learn/start', target),
  cancelLearning: () => post('/midi-learn/cancel'),
  controls: () => get<LearnedControl[]>('/controls'),
  pressControl: (control: Control) => post('/controls/press', control),
  learnControl: (control: Control) => post('/controls/learn', control),
  learnKey: (key: string) => post('/controls/learn/key', { key }),
  confirmLearning: () => post('/controls/learn/confirm'),
  cancelControlLearning: (control: Control) => post('/controls/learn/cancel', control),
  clearControl: (control: Control, part?: LearnedPart) => remove('/controls', { control, part }),
  clearKeyboardBinding: (channel: number) => remove(`/midi-bindings/keyboard/${channel}`),

  config: () => get<Config>('/config'),
  setAudioDevice: (name: string | null) => post('/config/audio-device', { name }),
  setSampleRate: (rate: number) => post('/config/sample-rate', { rate }),
  setOutputCount: (count: number) => post('/config/outputs', { count }),
  setIrFile: (path: string | null) => post('/config/ir-file', { path }),
  setOrgan: (path: string) => post('/config/organ', { path }),
  setAudioConfig: (settings: Partial<AudioConfig>) => post('/config/audio-settings', settings),
  updateMidiDevice: (device: Partial<MidiDevice> & { name: string }) => post('/config/midi-device', device),
  rescanMidi: () => post('/config/midi/rescan'),
  start: () => post('/config/start'),
  quit: () => post('/config/quit'),
  setLocale: (locale: string | null) => post('/config/locale', { locale }),

  browse: (path: string | null, exts: string) => {
    const query = new URLSearchParams({ exts })
    if (path) query.set('path', path)
    return get<Folder>(`/config/browse?${query}`)
  },
  addOrgan: (path: string) => post('/config/library/add-organ', { path, name: null }),
  removeOrgan: (path: string) => post('/config/library/remove-organ', { path })
}
