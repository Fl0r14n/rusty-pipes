import { t } from '../lib/i18n'
import { useAudio } from '../lib/queries'
import { Card } from '../molecules/Card'
import { RecordButton } from './RecordButton'
import { RecordingList } from './RecordingList'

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
          <RecordButton kind="audio" isRecording={audio.is_recording_audio} className="h-11 w-full" />
          <p className="mt-2 text-sm text-muted-foreground">{t('rec_audio_hint')}</p>
        </div>
      </div>
      <RecordingList />
    </Card>
  )
}
