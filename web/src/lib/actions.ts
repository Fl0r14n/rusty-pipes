import { toast } from 'sonner'
import { api, type AudioConfig, type AudioSettings, type MidiDevice } from './api'
import { t } from './i18n'
import { patchAudio, patchConfig, refresh } from './queries'

export const notify = (message: string) => toast(message)

export const notifyError = (errorKey: string, reason: string) => toast.error(t(errorKey, { err: reason }))

export const attempt = async (action: () => Promise<unknown>, errorKey: string, success?: string) => {
  try {
    await action()
    if (success) notify(success)
    return true
  } catch (error) {
    notifyError(errorKey, error instanceof Error ? error.message : String(error))
    return false
  }
}

export const changeSetting = async (settings: Partial<AudioConfig>, errorKey: string) => {
  patchConfig(settings)
  if (!(await attempt(() => api.setAudioConfig(settings), errorKey))) await refresh('config')
}

export const changeAudio = async (settings: Partial<AudioSettings>, save: () => Promise<unknown>, errorKey: string) => {
  patchAudio(settings)
  if (!(await attempt(save, errorKey))) await refresh('audio')
}

export const updateMidiDevice = (device: Partial<MidiDevice> & { name: string }) =>
  attempt(() => api.updateMidiDevice(device), 'err_update_fmt')
