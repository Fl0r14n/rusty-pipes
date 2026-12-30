import { FastForwardIcon, PlayIcon, RewindIcon, SquareIcon, XIcon } from 'lucide-react'
import { useState } from 'react'
import { Button } from '../atoms/button'
import { Slider } from '../atoms/slider'
import { attempt } from '../lib/actions'
import { api, type MidiFile } from '../lib/api'
import { formatTime } from '../lib/format'
import { t } from '../lib/i18n'
import { setPlayerProgress, useFileTitle } from '../lib/queries'

const SKIP_SECONDS = 15

export const PlayerBar = ({ file }: { file: MidiFile }) => {
  const { is_playing } = file
  const title = useFileTitle(file)

  // The server adds up quick taps, even from several tablets
  const skip = (seconds: number) => attempt(() => api.skipMidiFile(seconds), 'err_update_fmt')
  const playLabel = t(is_playing ? 'player_stop' : 'player_play')

  return (
    <div className="mx-auto flex w-full max-w-7xl flex-wrap items-center gap-x-4 gap-y-1">
      <div className="flex items-center gap-1">
        <Button
          variant="ghost"
          size="icon"
          title={t('player_back')}
          aria-label={t('player_back')}
          disabled={!is_playing}
          onClick={() => void skip(-SKIP_SECONDS)}>
          <RewindIcon />
        </Button>
        <Button
          size="icon"
          title={playLabel}
          aria-label={playLabel}
          onClick={() => void attempt(is_playing ? api.stopMidiFile : api.playMidiFile, 'err_update_fmt')}>
          {is_playing ? <SquareIcon /> : <PlayIcon />}
        </Button>
        <Button
          variant="ghost"
          size="icon"
          title={t('player_forward')}
          aria-label={t('player_forward')}
          disabled={!is_playing}
          onClick={() => void skip(SKIP_SECONDS)}>
          <FastForwardIcon />
        </Button>
      </div>
      <span className="min-w-0 flex-1 truncate text-sm sm:max-w-72 sm:flex-none">{title}</span>
      {/* A new key ends a drag when the playback ends */}
      <Position key={String(is_playing)} file={file} />
      <Button
        variant="ghost"
        size="icon"
        title={t('modal_btn_close')}
        aria-label={t('modal_btn_close')}
        onClick={() => void attempt(api.closeMidiFile, 'err_update_fmt')}>
        <XIcon />
      </Button>
    </div>
  )
}

const Position = ({ file: { name, is_playing, position, duration } }: { file: MidiFile }) => {
  const [dragged, setDragged] = useState<number>()
  const shown = dragged ?? position

  const seek = async (target: number) => {
    void setPlayerProgress({ is_playing, position: target, duration })
    await attempt(() => api.seekMidiFile(target), 'err_update_fmt')
  }

  return (
    <div className="order-last flex w-full items-center gap-3 sm:order-none sm:w-auto sm:flex-1">
      <Slider
        aria-label={name}
        className="py-2"
        value={[shown]}
        max={Math.max(duration, 1)}
        disabled={!is_playing}
        onValueChange={([next]) => setDragged(next)}
        onValueCommit={([next]) => next !== undefined && void seek(next)}
        // There is no commit if a drag ends where it started
        onLostPointerCapture={() => setDragged(undefined)}
        onKeyUp={() => setDragged(undefined)}
      />
      <output className="text-sm whitespace-nowrap text-muted-foreground tabular-nums">
        {formatTime(shown)} / {formatTime(duration)}
      </output>
    </div>
  )
}
