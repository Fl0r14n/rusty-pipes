import { attempt } from './actions'
import { api, type ConsoleButton } from './api'
import { sendCommand } from './connection'
import { useShortcuts } from './shortcuts'

// No letters: in the main window, they play notes
const BUTTONS = new Map<string, ConsoleButton>([
  ['*', { kind: 'set' }],
  ['Delete', { kind: 'cancel' }],
  ['-', { kind: 'previous' }],
  ['+', { kind: 'next' }],
  ['Backspace', { kind: 'backspace' }]
])

export const buttonOfKey = ({ key, code }: Pick<KeyboardEvent, 'key' | 'code'>): ConsoleButton | undefined => {
  if (/^[0-9]$/.test(key)) return { kind: 'digit', digit: Number(key) }
  return BUTTONS.get(code === 'NumpadDecimal' ? 'Delete' : key)
}

export const pressButton = (button: ConsoleButton) => {
  if (sendCommand({ type: 'PressButton', button })) return
  void attempt(() => api.pressButton(button), 'err_update_fmt')
}

/** Takes digits itself, because the number pad of a phone may not report its keys */
const NUMBER_FIELD = '[data-keypad]'

const pressKey = (event: KeyboardEvent) => {
  const button = buttonOfKey(event)
  if (!button) return
  const isTyped = button.kind === 'digit' || button.kind === 'backspace'
  if (isTyped && event.target instanceof Element && event.target.matches(NUMBER_FIELD)) return
  event.preventDefault()
  pressButton(button)
}

export const useCombinationKeys = () => useShortcuts(pressKey)
