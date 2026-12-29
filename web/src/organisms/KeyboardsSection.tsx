import { attempt } from '../lib/actions'
import { api, type Keyboard } from '../lib/api'
import { startLearning } from '../lib/connection'
import { t } from '../lib/i18n'
import { useKeyboards } from '../lib/queries'
import { EntryList } from './EntryList'

const describeInput = ({ input_device, input_channel }: Keyboard) => {
  if (input_device === null) return t('keyboards_not_assigned')
  return `${input_device}, ${t('channel_fmt', { num: (input_channel ?? 0) + 1 })}`
}

export const KeyboardsSection = () => {
  const { data: keyboards } = useKeyboards()
  return (
    <EntryList
      empty={t('keyboards_none')}
      entries={keyboards?.map(keyboard => ({
        id: keyboard.channel,
        name: keyboard.name,
        detail: describeInput(keyboard),
        onSelect: () => startLearning({ target: 'keyboard', channel: keyboard.channel }),
        removal:
          keyboard.input_device === null
            ? undefined
            : {
                label: t('stop_action_clear'),
                onRemove: () => attempt(() => api.clearKeyboardBinding(keyboard.channel), 'err_clear_fmt')
              }
      }))}
    />
  )
}
