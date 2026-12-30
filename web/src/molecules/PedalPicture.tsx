import { OPEN } from '../lib/format'

const CLOSED_ANGLE = -32
const OPEN_ANGLE = 8

interface PedalPictureProps {
  position: number
  color?: string | undefined
}

/** Seen from the side: the toe is up while the box is closed. */
export const PedalPicture = ({ position, color = 'var(--primary)' }: PedalPictureProps) => {
  const angle = CLOSED_ANGLE + (position / OPEN) * (OPEN_ANGLE - CLOSED_ANGLE)
  return (
    <span className="flex flex-col items-center gap-1">
      <svg aria-hidden viewBox="0 0 64 44" className="h-20 w-28">
        <path d="M6 42H58" stroke="var(--input)" strokeWidth={3} strokeLinecap="round" />
        <path d="M30 41V30" stroke="var(--input)" strokeWidth={5} />
        <g transform={`rotate(${angle} 30 29)`} data-angle={Math.round(angle)}>
          <rect x={6} y={25} width={50} height={6} rx={3} fill={color} />
          <path d="M14 25V31M20 25V31M40 25V31M46 25V31" stroke="var(--primary-foreground)" strokeWidth={1.5} />
        </g>
      </svg>
      <span className="text-sm text-muted-foreground tabular-nums">{Math.round((position / OPEN) * 100)}%</span>
    </span>
  )
}
