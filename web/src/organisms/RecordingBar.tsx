import { CircleIcon } from 'lucide-react'
import { useEffect, useState } from 'react'
import type { AudioSettings } from '../lib/api'
import { formatTime } from '../lib/format'
import { t } from '../lib/i18n'
import { RecordButton } from './RecordButton'

interface RecordingBarProps {
  audio: AudioSettings
  since: number
}

export const RecordingBar = ({ audio, since }: RecordingBarProps) => (
  <div data-recording className="mx-auto flex w-full max-w-7xl flex-wrap items-center gap-x-4 gap-y-2">
    <span className="flex flex-1 items-center gap-2 text-sm">
      <CircleIcon className="size-3 animate-pulse fill-red-500 text-red-500" />
      <span className="font-semibold tracking-wider">{t('recording_active')}</span>
      <Elapsed since={since} />
    </span>
    {audio.is_recording_midi && <RecordButton kind="midi" isRecording />}
    {audio.is_recording_audio && <RecordButton kind="audio" isRecording />}
  </div>
)

const Elapsed = ({ since }: { since: number }) => {
  const [now, setNow] = useState(Date.now)
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000)
    return () => clearInterval(timer)
  }, [])
  return <span className="text-muted-foreground tabular-nums">{formatTime(Math.max(0, now - since) / 1000)}</span>
}
