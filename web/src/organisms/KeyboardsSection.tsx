import { attempt } from '../lib/actions'
import { api, type Keyboard } from '../lib/api'
import { startLearning } from '../lib/connection'
import { t } from '../lib/i18n'
import { colorOf } from '../lib/keys'
import { useHeldNotes } from '../lib/notes'
import { useEnclosures, useKeyboards } from '../lib/queries'
import { KeyboardPicture } from '../molecules/KeyboardPicture'
import { PedalPicture } from '../molecules/PedalPicture'
import { EntryList } from './EntryList'

const describeInput = ({ input_device, input_channel }: Keyboard) => {
  if (input_device === null) return t('keyboards_not_assigned')
  return `${input_device}, ${t('channel_fmt', { num: (input_channel ?? 0) + 1 })}`
}

const PlayedKeyboard = ({ keyboard }: { keyboard: Keyboard }) => (
  <span className="mt-2 block">
    <KeyboardPicture
      firstNote={keyboard.first_note}
      keyCount={keyboard.key_count}
      isPedal={keyboard.is_pedal}
      color={colorOf(keyboard.channel)}
      held={useHeldNotes(keyboard.channel)}
    />
  </span>
)

export const KeyboardsSection = () => {
  const { data: keyboards = [], isPending } = useKeyboards()
  const { data: enclosures = [] } = useEnclosures()
  if (isPending) return null

  const keyboardEntries = keyboards.map(keyboard => ({
    id: `keyboard ${keyboard.channel}`,
    name: keyboard.name,
    detail: describeInput(keyboard),
    icon: <span className="size-3 shrink-0 self-start rounded-xs mt-1.5" style={{ backgroundColor: colorOf(keyboard.channel) }} />,
    picture: <PlayedKeyboard keyboard={keyboard} />,
    onSelect: () => startLearning({ target: 'keyboard', channel: keyboard.channel }),
    removal:
      keyboard.input_device === null
        ? undefined
        : { label: t('stop_action_clear'), onRemove: () => attempt(() => api.clearKeyboardBinding(keyboard.channel), 'err_clear_fmt') }
  }))
  const pedalEntries = enclosures.map(({ id, label, input, position }) => ({
    id: `enclosure ${id}`,
    name: label,
    detail: input ?? t('keyboards_not_assigned'),
    icon: <PedalPicture position={position} />,
    onSelect: () => startLearning({ target: 'enclosure', enclosure_id: id }),
    removal:
      input === null
        ? undefined
        : { label: t('stop_action_clear'), onRemove: () => attempt(() => api.clearEnclosureBinding(id), 'err_clear_fmt') }
  }))
  return <EntryList empty={t('keyboards_none')} entries={[...keyboardEntries, ...pedalEntries]} />
}
