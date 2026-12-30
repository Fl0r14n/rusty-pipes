import { CircleIcon, SquareIcon } from 'lucide-react'
import { Button } from '../atoms/button'
import { attempt } from '../lib/actions'
import { api } from '../lib/api'
import { t } from '../lib/i18n'
import { refresh } from '../lib/queries'

interface RecordButtonProps {
  kind: 'midi' | 'audio'
  isRecording: boolean
  className?: string
}

export const RecordButton = ({ kind, isRecording, className }: RecordButtonProps) => {
  const toggle = async () => {
    const setRecording = kind === 'midi' ? api.recordMidi : api.recordAudio
    await attempt(() => setRecording(!isRecording), 'err_recording_fmt')
    await refresh('audio')
  }
  return (
    <Button
      variant={isRecording ? 'destructive' : 'secondary'}
      aria-pressed={isRecording}
      className={className}
      onClick={() => void toggle()}>
      {isRecording ? <SquareIcon /> : <CircleIcon className="fill-red-500 text-red-500" />}
      {t(isRecording ? `rec_${kind}_stop` : `rec_${kind}_start`)}
    </Button>
  )
}
