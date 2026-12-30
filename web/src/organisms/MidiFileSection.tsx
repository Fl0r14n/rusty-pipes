import { FolderOpenIcon } from 'lucide-react'
import { useState } from 'react'
import { Button } from '../atoms/button'
import { attempt } from '../lib/actions'
import { api } from '../lib/api'
import { t } from '../lib/i18n'
import { refresh, useFileTitle, useKeyboards, useMidiFile } from '../lib/queries'
import { Card } from '../molecules/Card'
import { SelectSetting } from '../molecules/SelectSetting'
import { FileBrowser } from './FileBrowser'

const setKeyboard = async (channel: number, keyboard: number | null) => {
  await attempt(() => api.setMidiFileChannel(channel, keyboard), 'err_update_fmt')
  await refresh('midi-file')
}

const openFile = async (path: string) => {
  await attempt(() => api.openMidiFile(path), 'err_update_fmt')
  await refresh('midi-file')
}

export const MidiFileSection = () => {
  const { data: file, isPending } = useMidiFile()
  const { data: keyboards = [] } = useKeyboards()
  const title = useFileTitle(file)
  const [isBrowsing, setBrowsing] = useState(false)
  if (isPending) return null

  const channels = file?.channels ?? []
  const choices = [...keyboards.map(({ channel, name }) => ({ value: channel, label: name })), { value: null, label: t('file_off') }]
  return (
    <Card title={t('player_title')}>
      <div className="flex items-center gap-3">
        <Button variant="secondary" onClick={() => setBrowsing(true)}>
          <FolderOpenIcon />
          {t('player_choose')}
        </Button>
        <span className="min-w-0 truncate text-sm text-muted-foreground">{title ?? t('player_no_file')}</span>
      </div>
      {channels.length > 0 && (
        <>
          <p className="mt-4 mb-3 text-sm text-muted-foreground">{t('file_hint')}</p>
          <ul className="flex flex-col gap-2">
            {channels.map(({ channel, label, keyboard }) => (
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
        </>
      )}
      {isBrowsing && (
        <FileBrowser
          title={t('player_choose')}
          extensions="mid,midi"
          onPick={path => void openFile(path)}
          onClose={() => setBrowsing(false)}
        />
      )}
    </Card>
  )
}
