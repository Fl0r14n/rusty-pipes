import { Slider } from '../atoms/slider'
import type { Enclosure } from '../lib/api'
import { describePosition } from '../lib/crescendo'
import { OPEN } from '../lib/format'
import { usePedal } from '../lib/pedal'

interface SwellPedalProps {
  enclosure: Enclosure
  isLabeled?: boolean
}

export const SwellPedal = ({ enclosure, isLabeled = true }: SwellPedalProps) => {
  const { label, name } = enclosure
  const { shown, move } = usePedal(enclosure)
  return (
    <div className="mt-3 flex items-center gap-4" title={name}>
      {isLabeled && <span className="text-sm text-muted-foreground">{label}</span>}
      <Slider
        aria-label={label}
        className="max-w-xs py-2"
        value={[shown]}
        max={OPEN}
        onValueChange={([next]) => next !== undefined && move(next)}
      />
      <output className="min-w-12 text-right text-sm text-muted-foreground tabular-nums">{describePosition(enclosure, shown)}</output>
    </div>
  )
}
