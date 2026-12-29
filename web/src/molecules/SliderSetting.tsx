import { useRef, useState } from 'react'
import { Slider } from '../atoms/slider'

interface SliderSettingProps {
  label: string
  value: number
  min: number
  max: number
  step: number
  decimals?: number
  disabled?: boolean
  onCommit: (value: number) => void
}

const COMMIT_DELAY_MS = 150

export const SliderSetting = ({ label, value, min, max, step, decimals = 0, disabled = false, onCommit }: SliderSettingProps) => {
  const [moved, setMoved] = useState<number>()
  const timer = useRef<Timer>(undefined)
  const shown = moved ?? value

  const commit = (next: number) => {
    clearTimeout(timer.current)
    timer.current = setTimeout(() => {
      setMoved(undefined)
      onCommit(next)
    }, COMMIT_DELAY_MS)
  }

  return (
    <div className="flex items-center gap-4">
      <Slider
        aria-label={label}
        className="py-2"
        value={[shown]}
        min={min}
        // The saved value may be higher than the slider usually goes
        max={Math.max(max, value)}
        step={step}
        disabled={disabled}
        onValueChange={([next]) => {
          clearTimeout(timer.current)
          setMoved(next)
        }}
        onValueCommit={([next]) => next !== undefined && commit(next)}
      />
      <output className="min-w-14 text-right text-muted-foreground tabular-nums">{shown.toFixed(decimals)}</output>
    </div>
  )
}
