import { attempt } from '../lib/actions'
import { api, type RecordingFormat } from '../lib/api'
import { t } from '../lib/i18n'
import { patchAudio, refresh, useAudio } from '../lib/queries'
import { Card } from '../molecules/Card'
import { type Choice, SelectSetting } from '../molecules/SelectSetting'
import { RecordButton } from './RecordButton'
import { RecordingList } from './RecordingList'

const FORMATS: Choice<RecordingFormat>[] = [
  { value: 'wav', label: 'WAV (32 bit)' },
  { value: 'flac', label: 'FLAC (24 bit)' },
  { value: 'ogg', label: 'OGG (190 kbit/s)' }
]

const changeFormat = async (format: RecordingFormat) => {
  patchAudio({ recording_format: format })
  if (!(await attempt(() => api.setRecordingFormat(format), 'err_update_fmt'))) await refresh('audio')
}

export const RecordingSection = () => {
  const { data: audio } = useAudio()
  if (!audio) return null
  return (
    <Card title={t('recordings_title')}>
      <div className="mb-4 grid gap-4 border-b pb-4 sm:grid-cols-2">
        <div>
          <RecordButton kind="midi" isRecording={audio.is_recording_midi} className="h-11 w-full" />
          <p className="mt-2 text-sm text-muted-foreground">{t('rec_midi_hint')}</p>
        </div>
        <div>
          <div className="flex flex-wrap items-center gap-2">
            <RecordButton kind="audio" isRecording={audio.is_recording_audio} className="h-11 flex-1" />
            <SelectSetting
              label={t('rec_format')}
              className="data-[size=default]:h-11"
              value={audio.recording_format}
              choices={FORMATS}
              isDisabled={audio.is_recording_audio}
              onSelect={format => void changeFormat(format)}
            />
          </div>
          <p className="mt-2 text-sm text-muted-foreground">{t('rec_audio_hint_fmt', { format: audio.recording_format.toUpperCase() })}</p>
        </div>
      </div>
      <RecordingList />
    </Card>
  )
}
