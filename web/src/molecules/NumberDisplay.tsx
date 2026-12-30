import { cn } from 'cn'

const CELLS = [0, 1, 2]

interface NumberDisplayProps {
  label: string
  typedDigits: number[]
  /** Shown while nothing is typed */
  digits: string
  isDimmed: boolean
  onClick: () => void
}

export const NumberDisplay = ({ label, typedDigits, digits, isDimmed, onClick }: NumberDisplayProps) => {
  const isTyping = typedDigits.length > 0
  return (
    <button type="button" aria-label={label} className="group flex gap-1 rounded-lg outline-none" onClick={onClick}>
      {CELLS.map(cell => (
        <span
          key={cell}
          className={cn(
            'flex h-12 w-10 items-center justify-center rounded-md border bg-background font-mono text-2xl font-semibold tabular-nums',
            cell === typedDigits.length && 'group-focus:border-primary group-focus:ring-[3px] group-focus:ring-ring/50',
            isTyping && cell === typedDigits.length && 'border-primary',
            isDimmed && !isTyping && 'text-muted-foreground'
          )}>
          {(isTyping ? typedDigits[cell] : digits[cell]) ?? <span className="text-muted-foreground">–</span>}
        </span>
      ))}
    </button>
  )
}
