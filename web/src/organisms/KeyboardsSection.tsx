import { attempt } from '../lib/actions'
import { api, type Enclosure, type Keyboard } from '../lib/api'
import { startLearning } from '../lib/connection'
import { t } from '../lib/i18n'
import { arrangeKeyboards, colorOf } from '../lib/keys'
import { useHeldNotes } from '../lib/notes'
import { useEnclosures, useKeyboards } from '../lib/queries'
import { KeyboardPicture } from '../molecules/KeyboardPicture'
import { PedalPicture } from '../molecules/PedalPicture'
import { Divisionals } from './Divisionals'
import { EntryList } from './EntryList'
import { Generals } from './Generals'

const describeInput = ({ input_device, input_channel }: Keyboard) => {
  if (input_device === null) return t('keyboards_not_assigned')
  return `${input_device}, ${t('channel_fmt', { num: (input_channel ?? 0) + 1 })}`
}

const PlayedKeyboard = ({ keyboard }: { keyboard: Keyboard }) => (
  <KeyboardPicture
    firstNote={keyboard.first_note}
    keyCount={keyboard.key_count}
    isPedal={keyboard.is_pedal}
    color={colorOf(keyboard.channel)}
    held={useHeldNotes(keyboard.channel)}
  />
)

const ColorMark = ({ channels }: { channels: number[] }) => (
  <span className="mt-1.5 flex shrink-0 gap-1 self-start">
    {channels.map(channel => (
      <span key={channel} className="size-3 rounded-xs" style={{ backgroundColor: colorOf(channel) }} />
    ))}
  </span>
)

const toKeyboardEntry = (keyboard: Keyboard) => ({
  id: `keyboard ${keyboard.channel}`,
  name: keyboard.name,
  detail: describeInput(keyboard),
  icon: <ColorMark channels={[keyboard.channel]} />,
  picture: <PlayedKeyboard keyboard={keyboard} />,
  buttons: <Divisionals channel={keyboard.channel} keyboardName={keyboard.name} />,
  onSelect: () => startLearning({ target: 'keyboard', channel: keyboard.channel }),
  removal:
    keyboard.input_device === null
      ? undefined
      : { label: t('stop_action_clear'), onRemove: () => attempt(() => api.clearKeyboardBinding(keyboard.channel), 'err_clear_fmt') }
})

const toPedalEntry = ({ id, label, input, position, channels }: Enclosure) => ({
  id: `enclosure ${id}`,
  name: label,
  detail: input ?? t('keyboards_not_assigned'),
  icon: channels.length > 0 && <ColorMark channels={channels} />,
  picture: <PedalPicture position={position} color={channels.length === 1 ? colorOf(channels[0]) : undefined} />,
  onSelect: () => startLearning({ target: 'enclosure', enclosure_id: id }),
  removal:
    input === null
      ? undefined
      : { label: t('stop_action_clear'), onRemove: () => attempt(() => api.clearEnclosureBinding(id), 'err_clear_fmt') }
})

export const KeyboardsSection = () => {
  const { data: keyboards = [], isPending } = useKeyboards()
  const { data: enclosures = [] } = useEnclosures()
  if (isPending) return null

  const { manuals, pedalboards } = arrangeKeyboards(keyboards)
  return (
    <div className="flex flex-col gap-2">
      <EntryList isGrouped empty={keyboards.length === 0 && t('keyboards_none')} entries={manuals.map(toKeyboardEntry)} />
      <Generals />
      <EntryList isRow entries={enclosures.map(toPedalEntry)} />
      <EntryList entries={pedalboards.map(toKeyboardEntry)} />
    </div>
  )
}
