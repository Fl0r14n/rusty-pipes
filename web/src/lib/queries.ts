import { QueryClient, useQuery } from '@tanstack/react-query'
import {
  api,
  type AudioConfig,
  type AudioSettings,
  type Config,
  type Coupler,
  type Enclosure,
  type Keyboard,
  type MidiFile,
  type PlayerProgress,
  type Stop
} from './api'
import { titleOf } from './format'

export const queryClient = new QueryClient({
  defaultOptions: {
    // The server tells us when something changed
    queries: { staleTime: Infinity, refetchOnWindowFocus: false, retry: 1 }
  }
})

// Fetched by the connection
export const useTranslations = () => useQuery({ queryKey: ['translations'], queryFn: api.translations, enabled: false })
export const useOrgan = () => useQuery({ queryKey: ['organ'], queryFn: api.organ })
export const useStops = () => useQuery({ queryKey: ['stops'], queryFn: api.stops })
export const useEnclosures = () => useQuery({ queryKey: ['enclosures'], queryFn: api.enclosures })
export const useCouplers = () => useQuery({ queryKey: ['couplers'], queryFn: api.couplers })
export const useCombinations = () => useQuery({ queryKey: ['combinations'], queryFn: api.combinations })
export const useConcerts = () => useQuery({ queryKey: ['concerts'], queryFn: api.concerts })
export const useTremulants = () => useQuery({ queryKey: ['tremulants'], queryFn: api.tremulants })
export const useControls = () => useQuery({ queryKey: ['controls'], queryFn: api.controls })
export const useKeyboards = () => useQuery({ queryKey: ['keyboards'], queryFn: api.keyboards })
export const useMidiFile = () => useQuery({ queryKey: ['midi-file'], queryFn: api.midiFile })
export const useAudio = () => useQuery({ queryKey: ['audio'], queryFn: api.audio })
// Files can be added or removed without us
export const useRecordings = () => useQuery({ queryKey: ['recordings'], queryFn: api.recordings, refetchOnMount: 'always' })
/** The title of a file that is one of our recordings, or else its name */
export const useFileTitle = (file: Pick<MidiFile, 'name' | 'path'> | null | undefined) => {
  const { data: recordings } = useRecordings()
  const recording = recordings?.find(({ path }) => path === file?.path)
  return recording ? titleOf(recording) : file?.name
}
// The server doesn't tell when files are added to the folder
export const useReverbs = () =>
  useQuery({ queryKey: ['reverbs'], queryFn: api.reverbs, refetchOnMount: 'always', refetchOnWindowFocus: 'always' })
export const useConfig = () => useQuery({ queryKey: ['config'], queryFn: api.config })
// The desktop window can change the list without telling us
export const useOrgans = () => useQuery({ queryKey: ['organs'], queryFn: api.organs, refetchOnMount: 'always' })

export const patch = <T>(key: string, change: (data: T) => T) => {
  void queryClient.cancelQueries({ queryKey: [key] })
  queryClient.setQueryData<T>([key], data => data && change(data))
}

// The answer of a running request may be older than a change that has just arrived
const finishRequest = async (key: string, queryFn: () => Promise<unknown>) => {
  if (queryClient.isFetching({ queryKey: [key] }) > 0) {
    await queryClient.fetchQuery({ queryKey: [key], queryFn }).catch(console.warn)
  }
}

export const setActiveCouplers = async (active: string[]) => {
  await finishRequest('couplers', api.couplers)
  patch<Coupler[]>('couplers', couplers => couplers.map(coupler => ({ ...coupler, active: active.includes(coupler.id) })))
}

export const setEnclosurePosition = async (id: string, position: number) => {
  await finishRequest('enclosures', api.enclosures)
  patch<Enclosure[]>('enclosures', enclosures => enclosures.map(other => (other.id === id ? { ...other, position } : other)))
}

export const setPlayerProgress = async ({ is_playing, position, duration }: PlayerProgress) => {
  await finishRequest('midi-file', api.midiFile)
  patch<MidiFile>('midi-file', file => ({ ...file, is_playing, position, duration }))
}

export const setActiveChannels = async (active: Record<string, number[]>) => {
  await finishRequest('stops', api.stops)
  patch<Stop[]>('stops', stops => stops.map(stop => ({ ...stop, active_channels: active[stop.index] ?? [] })))
}

export const refresh = (key: string) => queryClient.invalidateQueries({ queryKey: [key] })

export const patchAudio = (change: Partial<AudioSettings>) => patch<AudioSettings>('audio', audio => ({ ...audio, ...change }))

export const patchConfig = (change: Partial<AudioConfig> & { organ_file?: string }) =>
  patch<Config>('config', config => ({
    ...config,
    settings: { ...config.settings, ...change }
  }))

/** Shows a new order of the manuals at once, given by their channels from below */
export const setManualPlaces = (channels: number[]) =>
  patch<Keyboard[]>('keyboards', keyboards =>
    keyboards.map(other => (channels.includes(other.channel) ? { ...other, place: channels.indexOf(other.channel) } : other))
  )

/** The same for the pedals, given by their IDs from left to right */
export const setPedalPlaces = (ids: string[]) =>
  patch<Enclosure[]>('enclosures', enclosures =>
    enclosures.map(other => (ids.includes(other.id) ? { ...other, place: ids.indexOf(other.id) } : other))
  )
