import { cn } from 'cn'
import { type PointerEvent, type ReactNode, useRef } from 'react'

const LONG_PRESS_MS = 500
const MAX_MOVE_PX = 8

interface TileProps {
  active: boolean
  onTap: () => void
  /** Long press or right click */
  onLongPress: () => void
  title?: string
  className?: string
  children: ReactNode
}

export const Tile = ({ active, onTap, onLongPress, title, className, children }: TileProps) => {
  const press = useRef({ timer: undefined as Timer | undefined, wasLong: false, x: 0, y: 0 })

  const cancel = () => clearTimeout(press.current.timer)
  const longPress = () => {
    cancel()
    // Touch screens report a long press as a right click, too
    if (press.current.wasLong) return
    press.current.wasLong = true
    onLongPress()
  }
  const start = (event: PointerEvent) => {
    cancel()
    press.current = {
      timer: event.button === 0 ? setTimeout(longPress, LONG_PRESS_MS) : undefined,
      wasLong: false,
      x: event.clientX,
      y: event.clientY
    }
  }
  const move = (event: PointerEvent) => {
    const { x, y } = press.current
    if (Math.hypot(event.clientX - x, event.clientY - y) > MAX_MOVE_PX) cancel()
  }

  return (
    <button
      type="button"
      aria-pressed={active}
      title={title}
      className={cn(
        'rounded-lg border bg-card p-3 text-left transition-colors select-none [-webkit-touch-callout:none]',
        'outline-none hover:border-primary focus-visible:ring-[3px] focus-visible:ring-ring/50 active:scale-[0.98]',
        active && 'border-primary bg-primary font-semibold text-primary-foreground',
        className
      )}
      onPointerDown={start}
      onPointerMove={move}
      onPointerUp={cancel}
      onPointerCancel={cancel}
      onPointerLeave={cancel}
      onContextMenu={event => {
        event.preventDefault()
        longPress()
      }}
      onClick={event => {
        // The click that ends a long press doesn't count. Clicks of the keyboard have no detail.
        if (event.detail === 0 || !press.current.wasLong) onTap()
      }}>
      {children}
    </button>
  )
}
