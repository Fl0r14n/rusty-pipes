import { cn } from 'cn'
import { useState } from 'react'

const CELLS = [0, 1, 2]

interface NumberDisplayProps {
  label: string
  typedDigits: number[]
  /** Shown while nothing is typed */
  digits: string
  isDimmed: boolean
  onDigit: (digit: number) => void
  onBackspace: () => void
}

/** Opens the number pad of a phone or tablet. Real keyboards are handled for the whole page. */
export const NumberDisplay = ({ label, typedDigits, digits, isDimmed, onDigit, onBackspace }: NumberDisplayProps) => {
  const typed = typedDigits.join('')
  const [known, setKnown] = useState(typed)
  // Ahead of the server while somebody types fast
  const [text, setText] = useState(typed)
  if (typed !== known) {
    setKnown(typed)
    setText(typed)
  }

  const change = (input: HTMLInputElement) => {
    const next = input.value.replace(/\D/g, '')
    if (next.length < text.length) onBackspace()
    const added = next.slice(text.length)
    for (const digit of added) onDigit(Number(digit))
    const isComplete = next.length >= CELLS.length
    setText(isComplete ? '' : next)
    if (isComplete) input.blur()
  }
  const isTyping = text !== ''
  return (
    <span className="group relative flex gap-1">
      <input
        data-keypad
        aria-label={label}
        inputMode="numeric"
        autoComplete="off"
        value={text}
        className="absolute inset-0 size-full cursor-pointer text-base opacity-0"
        onSelect={({ currentTarget }) => currentTarget.setSelectionRange(text.length, text.length)}
        onChange={({ target }) => change(target)}
      />
      {CELLS.map(cell => (
        <span
          key={cell}
          className={cn(
            'flex h-12 w-10 items-center justify-center rounded-md border bg-background font-mono text-2xl font-semibold tabular-nums max-lg:w-9',
            cell === text.length &&
              'group-has-[input:focus]:border-primary group-has-[input:focus]:ring-[3px] group-has-[input:focus]:ring-ring/50',
            isTyping && cell === text.length && 'border-primary',
            isDimmed && !isTyping && 'text-muted-foreground'
          )}>
          {(isTyping ? text[cell] : digits[cell]) ?? <span className="text-muted-foreground">–</span>}
        </span>
      ))}
    </span>
  )
}
