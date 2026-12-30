import { useRef, useState } from 'react'
import { Slider } from '../atoms/slider'
import { attempt } from '../lib/actions'
import { api, type Enclosure } from '../lib/api'
import { sendCommand } from '../lib/connection'
import { OPEN } from '../lib/format'
import { setEnclosurePosition } from '../lib/queries'

const REST_MS = 300

interface SwellPedalProps {
  enclosure: Enclosure
}

export const SwellPedal = ({ enclosure: { id, label, name, position } }: SwellPedalProps) => {
  // The server repeats each position a little later, which would pull the slider back during a drag
  const [moved, setMoved] = useState<number>()
  const timer = useRef<Timer>(undefined)
  const shown = moved ?? position

  const move = (next: number) => {
    setMoved(next)
    const isSent = sendCommand({ type: 'SetEnclosure', id, position: next })
    clearTimeout(timer.current)
    timer.current = setTimeout(() => {
      setMoved(undefined)
      if (isSent) return
      void setEnclosurePosition(id, next)
      void attempt(() => api.setEnclosure(id, next), 'err_update_fmt')
    }, REST_MS)
  }

  return (
    <div className="mt-3 flex items-center gap-4" title={name}>
      <span className="text-sm text-muted-foreground">{label}</span>
      <Slider
        aria-label={label}
        className="max-w-xs py-2"
        value={[shown]}
        max={OPEN}
        onValueChange={([next]) => next !== undefined && move(next)}
      />
      <output className="min-w-12 text-right text-sm text-muted-foreground tabular-nums">{Math.round((shown / OPEN) * 100)}%</output>
    </div>
  )
}
