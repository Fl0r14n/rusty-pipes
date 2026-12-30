import { CircleIcon, SquareIcon } from 'lucide-react'
import { Button } from '../atoms/button'
import { attempt } from '../lib/actions'
import { api } from '../lib/api'
import { t } from '../lib/i18n'
import { refresh, useAudio } from '../lib/queries'
import { Card } from '../molecules/Card'
import { RecordingList } from './RecordingList'

export const RecordingSection = () => {
  const { data: audio } = useAudio()
  if (!audio) return null
  return (
    <Card title={t('recordings_title')}>
      <div className="mb-4 grid gap-4 border-b pb-4 sm:grid-cols-2">
        <RecordButton kind="midi" isRecording={audio.is_recording_midi} setRecording={api.recordMidi} />
        <RecordButton kind="audio" isRecording={audio.is_recording_audio} setRecording={api.recordAudio} />
      </div>
      <RecordingList />
    </Card>
  )
}

interface RecordButtonProps {
  kind: 'midi' | 'audio'
  isRecording: boolean
  setRecording: (active: boolean) => Promise<unknown>
}

const RecordButton = ({ kind, isRecording, setRecording }: RecordButtonProps) => {
  const toggle = async () => {
    await attempt(() => setRecording(!isRecording), 'err_recording_fmt')
    await refresh('audio')
  }
  return (
    <div>
      <Button
        variant={isRecording ? 'destructive' : 'secondary'}
        aria-pressed={isRecording}
        className="h-11 w-full"
        onClick={() => void toggle()}>
        {isRecording ? <SquareIcon /> : <CircleIcon className="fill-red-500 text-red-500" />}
        {t(isRecording ? `rec_${kind}_stop` : `rec_${kind}_start`)}
      </Button>
      <p className="mt-2 text-sm text-muted-foreground">{t(`rec_${kind}_hint`)}</p>
    </div>
  )
}
