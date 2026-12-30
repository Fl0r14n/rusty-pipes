import { cn } from 'cn'
import { useMemo } from 'react'
import { listKeys } from '../lib/keys'

interface KeyboardPictureProps {
  firstNote: number
  keyCount: number
  isPedal: boolean
  color: string
  held: readonly number[]
}

const HEIGHT = 10

export const KeyboardPicture = ({ firstNote, keyCount, isPedal, color, held }: KeyboardPictureProps) => {
  const { keys, width } = useMemo(() => listKeys(firstNote, keyCount), [firstNote, keyCount])
  if (keys.length === 0) return null

  const gap = isPedal ? 0.3 : 0
  const sharpWidth = isPedal ? 0.5 : 0.6
  // The sharps are drawn last because they lie on top
  const drawn = keys.toSorted((a, b) => Number(a.isSharp) - Number(b.isSharp))
  return (
    <svg
      aria-hidden
      viewBox={`0 0 ${width} ${HEIGHT}`}
      preserveAspectRatio="none"
      className={cn('block w-full rounded-sm', isPedal ? 'h-14 max-w-2xl' : 'h-16 max-w-5xl')}>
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
