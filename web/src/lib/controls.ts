import { attempt } from './actions'
import { api, type LearnedControl } from './api'
import { sendCommand } from './connection'
import { nameOfKey } from './learned'
import { queryClient, useControls } from './queries'
import { useShortcuts } from './shortcuts'

const pressLearnedKey = (event: KeyboardEvent) => {
  if (event.shiftKey) return
  const name = nameOfKey(event.key)
  const learned = queryClient.getQueryData<LearnedControl[]>(['controls'])?.find(({ key }) => key === name)
  if (!learned) return
  event.preventDefault()
  const { control } = learned
  if (!sendCommand({ type: 'PressControl', control })) void attempt(() => api.pressControl(control), 'err_update_fmt')
}

export const useLearnedKeys = () => {
  useControls()
  useShortcuts(pressLearnedKey)
}
