import { useEffect } from 'react'
import { attempt } from './actions'
import { api, type ConsoleButton } from './api'
import { sendCommand } from './connection'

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

const KEEPS_ITS_KEYS = 'input:not([type=checkbox], [type=range], [data-keypad]), textarea, select, [contenteditable=true]'
/** Takes digits itself, because the number pad of a phone may not report its keys */
const NUMBER_FIELD = '[data-keypad]'
const OPEN_ABOVE_THE_PAGE = '[role=dialog], [role=alertdialog], [role=listbox]'

const pressKey = (event: KeyboardEvent) => {
  if (event.ctrlKey || event.metaKey || event.altKey || event.repeat) return
  if (event.target instanceof Element && event.target.matches(KEEPS_ITS_KEYS)) return
  const button = buttonOfKey(event)
  if (!button || document.querySelector(OPEN_ABOVE_THE_PAGE)) return
  const isTyped = button.kind === 'digit' || button.kind === 'backspace'
  if (isTyped && event.target instanceof Element && event.target.matches(NUMBER_FIELD)) return
  event.preventDefault()
  pressButton(button)
}

export const useCombinationKeys = () =>
  useEffect(() => {
    addEventListener('keydown', pressKey)
    return () => removeEventListener('keydown', pressKey)
  }, [])
