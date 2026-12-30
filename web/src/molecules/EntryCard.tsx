import { cn } from 'cn'
import { XIcon } from 'lucide-react'
import type { ReactNode, Ref } from 'react'
import { Button } from '../atoms/button'

export interface Entry<Id extends string | number> {
  id: Id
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
  /** A small button beside the name */
  tool?: ReactNode
}

interface EntryCardProps {
  entry: Entry<string | number>
  /** One of several in the same card */
  isGrouped?: boolean | undefined
  isDragging?: boolean
  /** To drag it, the last of the small buttons */
  handle?: ReactNode
  ref?: Ref<HTMLLIElement>
}

const TOOL_REM = 2.25

export const EntryCard = ({ entry, isGrouped, isDragging, handle, ref }: EntryCardProps) => {
  const { name, detail, badge, icon, picture, buttons, onSelect, removal, tool } = entry
  const toolCount = (tool ? 1 : 0) + (removal ? 1 : 0) + (handle ? 1 : 0)
  return (
    <li
      ref={ref}
      className={cn(
        'relative min-w-0 flex-1',
        isGrouped
          ? 'ring-primary ring-inset last:rounded-b-lg has-[>button:focus-visible]:ring-1 has-[>button:hover]:ring-1'
          : 'rounded-lg border bg-card has-[>button:focus-visible]:border-primary has-[>button:hover]:border-primary',
        badge && 'border-primary bg-secondary',
        isDragging && 'bg-card shadow-xl ring-1'
      )}>
      <button type="button" onClick={onSelect} className="block w-full cursor-pointer px-4 py-3 text-left outline-none">
        <span className="flex items-center gap-3" style={{ paddingRight: `${toolCount * TOOL_REM}rem` }}>
          {icon}
          <span className={cn('min-w-0 flex-1', picture && 'flex flex-wrap items-baseline justify-between gap-x-4')}>
            <span className="block max-w-full truncate font-semibold">{name}</span>
            <span className="block max-w-full truncate text-sm text-muted-foreground">{detail}</span>
          </span>
          {badge && <span className="text-xs font-bold tracking-wider text-primary uppercase">{badge}</span>}
        </span>
      </button>
      {picture && <div className="flex justify-center px-4 pb-3">{picture}</div>}
      {buttons && <div className="px-4 pb-3 text-center">{buttons}</div>}
      <span className={cn('absolute right-2 flex text-muted-foreground', picture ? 'top-1.5' : 'top-4')}>
        {tool}
        {removal && (
          <Button
            variant="ghost"
            size="icon"
            className="hover:bg-destructive! hover:text-white"
            title={removal.label}
            aria-label={removal.label}
            onClick={removal.onRemove}>
            <XIcon />
          </Button>
        )}
        {handle}
      </span>
    </li>
  )
}
