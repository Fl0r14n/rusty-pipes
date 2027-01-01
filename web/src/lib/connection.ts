import { useSyncExternalStore } from 'react'
import { attempt, notify, notifyError } from './actions'
import { api, type ConsoleButton, type Control, type LearnTarget, type Mode, type PlayerProgress } from './api'
import { setTranslations, t } from './i18n'
import { isSameControl } from './learned'
import { setHeldNotes } from './notes'
import { queryClient, setActiveChannels, setActiveCouplers, setEnclosurePosition, setPlayerProgress } from './queries'

type ServerMessage =
  | { type: 'Refetch' }
  | { type: 'StopsChanged'; active_channels: Record<string, number[]> }
  | { type: 'CouplersChanged'; active: string[] }
  | { type: 'EnclosureChanged'; id: string; position: number }
  | { type: 'CommandDone' }
  | { type: 'CommandFailed'; reason: string }
  | { type: 'CombinationsChanged' }
  | { type: 'TremulantsChanged' }
  | { type: 'ConcertsChanged' }
  | { type: 'KeyboardsChanged' }
  | { type: 'AudioChanged' }
  | { type: 'ReverbsChanged' }
  | { type: 'RecordingsChanged' }
  | { type: 'RecordingDone'; name: string | null }
  | { type: 'RecordingFailed'; reason: string }
  | { type: 'ReverbFailed'; reason: string }
  | { type: 'MidiFileChanged' }
  | ({ type: 'MidiFileProgress' } & PlayerProgress)
  | { type: 'NotesChanged'; notes: Record<string, number[]> }
  | { type: 'LoadingProgress'; percent: number; message: string }
  | { type: 'LoadingComplete' }
  | { type: 'MidiLearn'; state: string; event_description: string | null }
  | { type: 'ControlsChanged' }
  | ({ type: 'ControlLearning' } & ControlLearning)

interface ControlLearning {
  control: Control
  state: 'waiting' | 'learned' | 'conflict' | 'refused' | 'timed_out' | 'cancelled'
  /** The MIDI event or key that was pressed */
  input: string | null
  /** What it is used for already, or why it can't be used */
  detail: string | null
}

type Command =
  | { type: 'SetStop'; index: number; active: boolean; channel: number | null }
  | { type: 'SetCoupler' | 'SetTremulant'; id: string; active: boolean }
  | { type: 'SetEnclosure'; id: string; position: number }
  | { type: 'PressButton'; button: ConsoleButton }
  | { type: 'PressControl'; control: Control }
  | { type: 'SetKeys'; keys: [channel: number, note: number][] }

interface State {
  status: 'connecting' | 'connected' | 'reconnecting'
  mode: Mode | 'unknown'
  loading: { percent: number; message: string } | null
  learning: { target: string; state: 'waiting' | 'captured' | 'timed_out'; event: string } | null
  controlLearning: ControlLearning | null
}

const MIN_DELAY_MS = 500
const MAX_DELAY_MS = 3000
const CONNECT_TIMEOUT_MS = 5000
/** A connection can stay open for minutes after the network is gone. */
const ANSWER_TIMEOUT_MS = 2000
/** Keeps the loading dialog open until the organ is shown, or the next one starts loading. */
const LOADING_GRACE_MS = 800

let state: State = { status: 'connecting', mode: 'unknown', loading: null, learning: null, controlLearning: null }
const listeners = new Set<() => void>()

const update = (change: Partial<State>) => {
  state = { ...state, ...change }
  listeners.forEach(listener => listener())
}

export const useConnection = () => {
  return useSyncExternalStore(
    listener => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    () => state
  )
}

let loadingTimer: Timer | undefined

const setLoading = (loading: State['loading']) => {
  clearTimeout(loadingTimer)
  update({ loading })
}

const setMode = (mode: Mode) => {
  if (mode === state.mode) return
  // Nothing of the previous organ may stay visible
  queryClient.removeQueries({ predicate: query => query.queryKey[0] !== 'translations' })
  update({ mode })
  if (mode === 'play') setLoading(null)
  else if (mode === 'idle' && !state.loading) setLoading({ percent: 0, message: '' })
}

const refetchAll = async () => {
  try {
    const [translations, { mode }] = await Promise.all([api.translations(), api.mode()])
    setTranslations(translations)
    queryClient.setQueryData(['translations'], translations)
    setMode(mode)
    await queryClient.invalidateQueries({
      predicate: query => query.queryKey[0] !== 'translations'
    })
  } catch (error) {
    console.warn(error)
    if (state.status === 'connected') setTimeout(() => void refetchAll(), MIN_DELAY_MS)
  }
}

export const changeLanguage = async (locale: string | null) => {
  await attempt(() => api.setLocale(locale), 'err_update_fmt')
  await refetchAll()
}

let learnTimer: Timer | undefined

export const startLearning = async (target: LearnTarget) => {
  await attempt(async () => {
    const { target_name } = await api.startLearning(target)
    clearTimeout(learnTimer)
    update({ learning: { target: target_name ?? '', state: 'waiting', event: '' } })
  }, 'err_learn_fmt')
}

export const cancelLearning = () => {
  const wasWaiting = state.learning?.state === 'waiting'
  clearTimeout(learnTimer)
  update({ learning: null })
  if (wasWaiting) api.cancelLearning().catch(console.warn)
}

const handleLearning = (learnState: string, event: string) => {
  if (state.learning?.state !== 'waiting') return
  if (learnState === 'captured' || learnState === 'timed_out') {
    update({ learning: { ...state.learning, state: learnState, event } })
    if (learnState === 'captured') notify(t('toast_learned_fmt', { event }))
    learnTimer = setTimeout(() => update({ learning: null }), 1300)
  } else if (learnState === 'idle') {
    update({ learning: null })
  }
}

export const startControlLearning = async (control: Control) => {
  update({ controlLearning: { control, state: 'waiting', input: null, detail: null } })
  const isStarted = await attempt(() => api.learnControl(control), 'err_learn_fmt')
  if (!isStarted) update({ controlLearning: null })
}

export const cancelControlLearning = () => {
  if (!state.controlLearning) return
  const { control } = state.controlLearning
  update({ controlLearning: null })
  api.cancelControlLearning(control).catch(console.warn)
}

const handleControlLearning = ({ control, state: learnState, input, detail }: ControlLearning) => {
  if (!state.controlLearning) return
  if (!isSameControl(control, state.controlLearning.control)) {
    // Another page has started to learn, which ends it here
    if (learnState === 'waiting') update({ controlLearning: null })
    return
  }
  const isOver = learnState === 'learned' || learnState === 'timed_out' || learnState === 'cancelled'
  update({ controlLearning: isOver ? null : { control, state: learnState, input, detail } })
}

const handleMessage = (message: ServerMessage) => {
  const refresh = (key: string) => queryClient.invalidateQueries({ queryKey: [key] })
  switch (message.type) {
    case 'Refetch':
      void refetchAll()
      break
    case 'StopsChanged':
      void setActiveChannels(message.active_channels)
      break
    case 'CouplersChanged':
      void setActiveCouplers(message.active)
      break
    case 'EnclosureChanged':
      void setEnclosurePosition(message.id, message.position)
      break
    case 'CommandFailed':
      notifyError('err_update_fmt', message.reason)
      void refetchAll()
      break
    case 'CombinationsChanged':
      void refresh('combinations')
      break
    case 'ConcertsChanged':
      void refresh('concerts')
      break
    case 'TremulantsChanged':
      void refresh('tremulants')
      break
    case 'KeyboardsChanged':
      void refresh('keyboards')
      void refresh('controls')
      void refresh('enclosures')
      break
    case 'MidiFileChanged':
      void refresh('midi-file')
      break
    case 'MidiFileProgress':
      void setPlayerProgress(message)
      break
    case 'NotesChanged':
      setHeldNotes(message.notes)
      break
    case 'AudioChanged':
      void refresh('audio')
      break
    case 'ReverbsChanged':
      void refresh('reverbs')
      void refresh('audio')
      break
    case 'RecordingsChanged':
      void refresh('recordings')
      break
    case 'RecordingFailed':
      notifyError('err_recording_fmt', message.reason)
      break
    case 'ReverbFailed':
      notifyError('err_reverb_fmt', message.reason)
      break
    case 'RecordingDone':
      notify(
        t(message.name === null ? 'recording_nothing' : message.name.endsWith('.mid') ? 'toast_rec_midi_saved' : 'toast_rec_audio_saved')
      )
      break
    case 'MidiLearn':
      handleLearning(message.state, message.event_description ?? '')
      break
    case 'ControlsChanged':
      void refresh('controls')
      break
    case 'ControlLearning':
      handleControlLearning(message)
      break
    case 'LoadingProgress':
      setLoading({ percent: message.percent, message: message.message })
      break
    case 'LoadingComplete':
      clearTimeout(loadingTimer)
      loadingTimer = setTimeout(() => setLoading(null), LOADING_GRACE_MS)
      break
  }
}

let socket: WebSocket | undefined
let retryTimer: Timer | undefined
let answerTimer: Timer | undefined
let retryDelay = MIN_DELAY_MS

export const connect = () => {
  clearTimeout(retryTimer)
  const current = new WebSocket(`${location.protocol.replace('http', 'ws')}//${location.host}/ws`)
  socket = current
  // Some browsers wait very long for a server that doesn't answer
  const timeout = setTimeout(() => current.close(), CONNECT_TIMEOUT_MS)

  current.onopen = () => {
    clearTimeout(timeout)
    retryDelay = MIN_DELAY_MS
    update({ status: 'connected' })
    void refetchAll()
  }
  current.onmessage = event => {
    clearTimeout(answerTimer)
    answerTimer = undefined
    handleMessage(JSON.parse(event.data))
  }
  current.onclose = () => {
    clearTimeout(timeout)
    if (socket !== current) return
    clearTimeout(answerTimer)
    answerTimer = undefined
    socket = undefined
    // The progress of learning only comes over this connection
    update({ status: 'reconnecting', controlLearning: null })
    setHeldNotes({})
    // A proxy may let only the REST requests through
    void refetchAll()
    retryTimer = setTimeout(connect, retryDelay)
    retryDelay = Math.min(retryDelay * 2, MAX_DELAY_MS)
  }
}

/** Returns false if the command has to be sent over REST instead. */
export const sendCommand = (command: Command) => {
  if (socket?.readyState !== WebSocket.OPEN) return false
  const current = socket
  current.send(JSON.stringify(command))
  answerTimer ??= setTimeout(() => {
    current.close()
    // The browser reports the end only after waiting for the other side
    current.onclose?.(new CloseEvent('close'))
  }, ANSWER_TIMEOUT_MS)
  return true
}

export const reconnectNow = () => {
  if (socket) return
  retryDelay = MIN_DELAY_MS
  connect()
}
