import { useRef, useState } from 'react'
import { attempt } from './actions'
import { api, type Enclosure } from './api'
import { sendCommand } from './connection'
import { setEnclosurePosition } from './queries'

const REST_MS = 300

/** The position of a pedal and a way to move it */
export const usePedal = ({ id, position }: Enclosure) => {
  // The server repeats each position a little later, which would pull the pedal back during a drag
  const [moved, setMoved] = useState<number>()
  const timer = useRef<Timer>(undefined)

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

  return { shown: moved ?? position, move }
}
