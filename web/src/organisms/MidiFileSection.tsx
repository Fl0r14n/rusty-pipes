import { attempt } from '../lib/actions'
import { api } from '../lib/api'
import { t } from '../lib/i18n'
import { refresh, useKeyboards, useMidiFile } from '../lib/queries'
import { Card } from '../molecules/Card'
import { SelectSetting } from '../molecules/SelectSetting'

const setKeyboard = async (channel: number, keyboard: number | null) => {
  await attempt(() => api.setMidiFileChannel(channel, keyboard), 'err_update_fmt')
  await refresh('midi-file')
}

export const MidiFileSection = () => {
  const { data: file } = useMidiFile()
  const { data: keyboards = [] } = useKeyboards()
  if (!file) return null

  const choices = [...keyboards.map(({ channel, name }) => ({ value: channel, label: name })), { value: null, label: t('file_off') }]
  return (
    <div className="mt-6">
      <Card title={`${t('file_title')}: ${file.name}`}>
        <p className="mb-3 text-sm text-muted-foreground">{t('file_hint')}</p>
        <ul className="flex flex-col gap-2">
          {file.channels.map(({ channel, label, keyboard }) => (
            <li key={channel} className="flex items-center justify-between gap-3">
              <span className="min-w-0 truncate">{label}</span>
              <SelectSetting<number | null>
                label={label}
                value={keyboard}
                choices={choices}
                onSelect={choice => void setKeyboard(channel, choice)}
                className="w-44 shrink-0"
              />
            </li>
          ))}
        </ul>
      </Card>
    </div>
  )
}
