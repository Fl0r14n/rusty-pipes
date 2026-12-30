import { CircleIcon } from 'lucide-react'
import { useEffect, useState } from 'react'
import { Button } from '../atoms/button'
import { formatTime } from '../lib/format'
import { t } from '../lib/i18n'
import { useAudio } from '../lib/queries'

export const RecordingBadge = ({ onSelect }: { onSelect: () => void }) => {
  const { data: audio } = useAudio()
  if (!audio || audio.recording_since === null) return null
  const kinds = [audio.is_recording_midi && 'MIDI', audio.is_recording_audio && 'WAV'].filter(Boolean).join(' + ')
  return (
    <Button variant="outline" data-recording className="border-destructive! px-3" aria-label={t('recording_active')} onClick={onSelect}>
      <CircleIcon className="size-3 animate-pulse fill-red-500 text-red-500" />
      <span className="hidden sm:inline">{kinds}</span>
      <Elapsed since={audio.recording_since} />
    </Button>
  )
}

const Elapsed = ({ since }: { since: number }) => {
  const [now, setNow] = useState(Date.now)
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000)
    return () => clearInterval(timer)
  }, [])
  return <span className="tabular-nums">{formatTime(Math.max(0, now - since) / 1000)}</span>
}
