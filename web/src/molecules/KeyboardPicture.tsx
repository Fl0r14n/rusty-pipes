import { cn } from 'cn'
import { type PointerEvent, useMemo, useRef } from 'react'
import { listKeys } from '../lib/keys'

interface KeyboardPictureProps {
  firstNote: number
  keyCount: number
  isPedal: boolean
  color: string
  held: readonly number[]
  /** All keys that are held here with the mouse or with fingers */
  onPlay: (notes: number[]) => void
}

const HEIGHT = 10

const findNote = ({ currentTarget, clientX, clientY }: PointerEvent<SVGElement>) => {
  const key = document.elementFromPoint(clientX, clientY)
  const note = key instanceof SVGElement && currentTarget.contains(key) ? key.dataset.note : undefined
  return note === undefined ? undefined : Number(note)
}

export const KeyboardPicture = ({ firstNote, keyCount, isPedal, color, held, onPlay }: KeyboardPictureProps) => {
  const { keys, width } = useMemo(() => listKeys(firstNote, keyCount), [firstNote, keyCount])
  const pointers = useRef(new Map<number, number | undefined>())
  if (keys.length === 0) return null

  const play = (pointer: number, note: number | undefined) => {
    if (pointers.current.get(pointer) === note) return
    pointers.current.set(pointer, note)
    onPlay([...new Set(pointers.current.values())].filter(other => other !== undefined))
  }
  const release = ({ pointerId }: PointerEvent) => {
    if (!pointers.current.has(pointerId)) return
    play(pointerId, undefined)
    pointers.current.delete(pointerId)
  }

  const gap = isPedal ? 0.3 : 0
  const sharpWidth = isPedal ? 0.5 : 0.6
  // The sharps are drawn last because they lie on top
  const drawn = keys.toSorted((a, b) => Number(a.isSharp) - Number(b.isSharp))
  return (
    <svg
      aria-hidden
      onPointerDown={event => {
        if (event.button !== 0) return
        event.currentTarget.setPointerCapture(event.pointerId)
        play(event.pointerId, findNote(event))
      }}
      onPointerMove={event => pointers.current.has(event.pointerId) && play(event.pointerId, findNote(event))}
      onPointerUp={release}
      onPointerCancel={release}
      onLostPointerCapture={release}
      viewBox={`0 0 ${width} ${HEIGHT}`}
      preserveAspectRatio="none"
      className={cn('block w-full cursor-pointer touch-pan-y rounded-sm select-none', isPedal ? 'h-14 max-w-2xl' : 'h-16 max-w-5xl')}>
      {drawn.map(({ note, isSharp, position }) => {
        const natural = isPedal ? '#c39a6b' : '#e9ebef'
        return (
          <rect
            key={note}
            data-note={note}
            data-held={held.includes(note)}
            x={isSharp ? position - sharpWidth / 2 : position + gap / 2}
            y={0}
            width={isSharp ? sharpWidth : 1 - gap}
            height={isSharp ? HEIGHT * 0.6 : HEIGHT}
            fill={held.includes(note) ? color : isSharp ? '#1b1d22' : natural}
            stroke="#1b1d22"
            strokeWidth={1}
            vectorEffect="non-scaling-stroke"
          />
        )
      })}
    </svg>
  )
}
