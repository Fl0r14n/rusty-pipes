import { cn } from 'cn'
import { XIcon } from 'lucide-react'
import type { ReactNode } from 'react'
import { Button } from '../atoms/button'
import { Empty } from '../atoms/Empty'

export interface Entry {
  id: string | number
  name: string
  detail: string
  badge?: string | undefined
  /** In front of the name */
  icon?: ReactNode
  /** Below the name, centered. The detail then goes to the right of the name if there is room. */
  picture?: ReactNode
  /** Buttons of their own, below everything else */
  buttons?: ReactNode
  onSelect: () => void
  removal?: { label: string; onRemove: () => void } | undefined
}

interface EntryListProps {
  entries?: Entry[] | undefined
  empty?: ReactNode
  /** Side by side, except on a phone held upright */
  isRow?: boolean
  /** All in one card */
  isGrouped?: boolean
}

export const EntryList = ({ entries, empty, isRow, isGrouped }: EntryListProps) => {
  if (entries?.length === 0) return empty ? <Empty>{empty}</Empty> : null
  return (
    <ul className={cn('flex flex-col', isGrouped ? 'divide-y rounded-lg border bg-card' : 'gap-2', isRow && 'sm:flex-row')}>
      {entries?.map(({ id, name, detail, badge, icon, picture, buttons, onSelect, removal }) => (
        <li
          key={id}
          className={cn(
            'relative min-w-0 flex-1',
            isGrouped
              ? 'ring-primary ring-inset first:rounded-t-lg last:rounded-b-lg focus-within:ring-1 hover:ring-1'
              : 'rounded-lg border bg-card focus-within:border-primary hover:border-primary',
            badge && 'border-primary bg-secondary'
          )}>
          <button type="button" onClick={onSelect} className="block w-full px-4 py-3 text-left outline-none">
            <span className={cn('flex items-center gap-3', removal && 'pr-10')}>
              {icon}
              <span className={cn('min-w-0 flex-1', picture && 'flex flex-wrap items-baseline justify-between gap-x-4')}>
                <span className="block max-w-full truncate font-semibold">{name}</span>
                <span className="block max-w-full truncate text-sm text-muted-foreground">{detail}</span>
              </span>
              {badge && <span className="text-xs font-bold tracking-wider text-primary uppercase">{badge}</span>}
            </span>
            {picture && <span className="mt-3 flex justify-center">{picture}</span>}
          </button>
          {buttons && <div className="px-4 pb-3 text-center">{buttons}</div>}
          {removal && (
            <Button
              variant="ghost"
              size="icon"
              className={cn('absolute right-2 text-muted-foreground hover:bg-destructive! hover:text-white', picture ? 'top-1.5' : 'top-4')}
              title={removal.label}
              aria-label={removal.label}
              onClick={removal.onRemove}>
              <XIcon />
            </Button>
          )}
        </li>
      ))}
    </ul>
  )
}
