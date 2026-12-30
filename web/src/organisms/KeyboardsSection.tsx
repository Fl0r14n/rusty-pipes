import { Undo2Icon } from 'lucide-react'
import { type ReactNode, useEffect } from 'react'
import { Button } from '../atoms/button'
import { attempt } from '../lib/actions'
import { api, type Enclosure, type Keyboard } from '../lib/api'
import { startLearning } from '../lib/connection'
import { describePosition } from '../lib/format'
import { t } from '../lib/i18n'
import { arrangeKeyboards, colorOf, SHARED_COLOR } from '../lib/keys'
import { useHeldNotes } from '../lib/notes'
import { usePedal } from '../lib/pedal'
import { releasePlayedNotes, setPlayedNotes } from '../lib/played'
import { refresh, setManualPlaces, setPedalPlaces, useEnclosures, useKeyboards } from '../lib/queries'
import { ColorMark } from '../molecules/ColorMark'
import { KeyboardPicture } from '../molecules/KeyboardPicture'
import { PedalPicture } from '../molecules/PedalPicture'
import { AddManual } from './AddManual'
import { AddPedal } from './AddPedal'
import { ChooseStepsDialog } from './ChooseStepsDialog'
import { ChooseStopsDialog } from './ChooseStopsDialog'
import { Divisionals } from './Divisionals'
import { EditAdded } from './EditAdded'
import { EntryList } from './EntryList'
import { Generals } from './Generals'

const describeInput = ({ input_device, input_channel }: Keyboard) => {
  if (input_device === null) return t('keyboards_not_assigned')
  return `${input_device}, ${t('channel_fmt', { num: (input_channel ?? 0) + 1 })}`
}

const PlayedKeyboard = ({ keyboard }: { keyboard: Keyboard }) => {
  const { channel } = keyboard
  const held = useHeldNotes(channel)
  // A picture that disappears under a finger never hears that it was lifted
  useEffect(() => () => releasePlayedNotes(channel), [channel])
  return (
    <KeyboardPicture
      firstNote={keyboard.first_note}
      keyCount={keyboard.key_count}
      isPedal={keyboard.is_pedal}
      color={colorOf(channel)}
      held={held}
      onPlay={notes => setPlayedNotes(channel, notes)}
    />
  )
}

const MovedPedal = ({ enclosure }: { enclosure: Enclosure }) => {
  const { shown, move } = usePedal(enclosure)
  return (
    <PedalPicture
      label={enclosure.label}
      position={shown}
      caption={describePosition(enclosure, shown)}
      onMove={move}
      color={colorsOf(enclosure).length === 1 ? colorsOf(enclosure)[0] : undefined}
    />
  )
}

const colorsOf = ({ is_added, channels }: Enclosure) => (is_added ? [SHARED_COLOR] : channels.map(colorOf))

const setManualOrder = async (channels: number[]) => {
  setManualPlaces(channels)
  if (!(await attempt(() => api.setManualOrder(channels), 'err_save_fmt'))) await refresh('keyboards')
}

const setPedalOrder = async (ids: string[]) => {
  setPedalPlaces(ids)
  if (!(await attempt(() => api.setPedalOrder(ids), 'err_save_fmt'))) await refresh('enclosures')
}

const toKeyboardEntry = (keyboard: Keyboard) => {
  const { channel, name } = keyboard
  return {
    id: channel,
    name,
    detail: describeInput(keyboard),
    icon: <ColorMark colors={[colorOf(channel)]} />,
    picture: <PlayedKeyboard keyboard={keyboard} />,
    buttons: <Divisionals channel={channel} keyboardName={name} />,
    onSelect: () => startLearning({ target: 'keyboard', channel }),
    removal:
      keyboard.input_device === null
        ? undefined
        : { label: t('stop_action_clear'), onRemove: () => attempt(() => api.clearKeyboardBinding(channel), 'err_clear_fmt') },
    tool: keyboard.is_added && (
      <EditAdded
        name={name}
        label={t('manual_edit')}
        chooseLabel={t('stops_choose')}
        removeLabel={t('manual_remove')}
        removeHint={t('manual_remove_hint')}
        toChooser={onClose => <ChooseStopsDialog manual={keyboard} onClose={onClose} />}
        onRename={typed => attempt(() => api.changeManual(channel, { name: typed }), 'err_save_fmt')}
        onRemove={() => void attempt(() => api.removeManual(channel), 'err_update_fmt')}
      />
    )
  }
}

const toPedalEntry = (enclosure: Enclosure) => {
  const { id, label, input } = enclosure
  return {
    id,
    name: label,
    detail: input ?? t('keyboards_not_assigned'),
    icon: colorsOf(enclosure).length > 0 && <ColorMark colors={colorsOf(enclosure)} />,
    picture: <MovedPedal enclosure={enclosure} />,
    onSelect: () => startLearning({ target: 'enclosure', enclosure_id: id }),
    removal:
      input === null
        ? undefined
        : { label: t('stop_action_clear'), onRemove: () => attempt(() => api.clearEnclosureBinding(id), 'err_clear_fmt') },
    tool: enclosure.is_added && (
      <EditAdded
        name={label}
        label={t('pedal_edit')}
        chooseLabel={t('steps_choose')}
        removeLabel={t('pedal_remove')}
        removeHint={t('pedal_remove_hint')}
        toChooser={onClose => <ChooseStepsDialog pedal={enclosure} onClose={onClose} />}
        onRename={typed => attempt(() => api.changePedal(id, { name: typed }), 'err_save_fmt')}
        onRemove={() => void attempt(() => api.removePedal(id), 'err_update_fmt')}
      />
    )
  }
}

interface PanelHeaderProps {
  title: string
  hint?: string
  /** Whether the player has changed the order */
  isMoved: boolean
  onReset: () => void
  /** The button to add another one */
  children: ReactNode
}

const PanelHeader = ({ title, hint, isMoved, onReset, children }: PanelHeaderProps) => (
  <div className="py-1.5 pr-2 pl-4">
    <div className="flex flex-wrap items-center justify-end gap-x-1">
      <h2 className="mr-auto py-1.5 font-semibold">{title}</h2>
      {isMoved && (
        <Button variant="ghost" size="sm" className="text-muted-foreground" onClick={onReset}>
          <Undo2Icon />
          {t('manual_order_reset')}
        </Button>
      )}
      {children}
    </div>
    {hint && <p className="pr-2 pb-1.5 text-sm text-muted-foreground">{hint}</p>}
  </div>
)

export const KeyboardsSection = () => {
  const { data: keyboards = [], isPending } = useKeyboards()
  const { data: enclosures = [] } = useEnclosures()
  if (isPending) return null

  const { manuals, pedalboards } = arrangeKeyboards(keyboards)
  const pedals = enclosures.toSorted((a, b) => a.place - b.place)
  const areManualsMoved = manuals.some(({ channel }, i) => channel < (manuals[i + 1]?.channel ?? 0))
  const arePedalsMoved = pedals.some(({ id }, i) => id !== enclosures[i]?.id)
  const label = t('manual_move')
  return (
    <div className="flex flex-col gap-2">
      <EntryList
        empty={keyboards.length === 0 && t('keyboards_none')}
        entries={manuals.map(toKeyboardEntry)}
        sorting={manuals.length > 1 ? { label, onOrder: channels => void setManualOrder(channels.toReversed()) } : undefined}
        header={
          <PanelHeader title={t('manuals')} hint={t('keyboards_hint')} isMoved={areManualsMoved} onReset={() => void setManualOrder([])}>
            <AddManual manualCount={manuals.length} />
          </PanelHeader>
        }
      />
      <Generals />
      <EntryList
        isRow
        entries={pedals.map(toPedalEntry)}
        sorting={pedals.length > 1 ? { label, onOrder: ids => void setPedalOrder(ids) } : undefined}
        header={
          <PanelHeader title={t('pedals')} isMoved={arePedalsMoved} onReset={() => void setPedalOrder([])}>
            <AddPedal />
          </PanelHeader>
        }
      />
      <EntryList entries={pedalboards.map(toKeyboardEntry)} />
    </div>
  )
}
