import { useSortable } from '@dnd-kit/react/sortable'
import { MenuIcon } from 'lucide-react'
import { Button } from '../atoms/button'
import { type Entry, EntryCard } from './EntryCard'

interface SortableCardProps {
  entry: Entry<string | number>
  index: number
  label: string
  isGrouped?: boolean | undefined
}

export const SortableCard = ({ entry, index, label, isGrouped }: SortableCardProps) => {
  const { ref, handleRef, isDragging } = useSortable({ id: entry.id, index })
  return (
    <EntryCard
      ref={ref}
      entry={entry}
      isGrouped={isGrouped}
      isDragging={isDragging}
      handle={
        <Button
          ref={handleRef}
          variant="ghost"
          size="icon"
          className="cursor-grab touch-none active:cursor-grabbing"
          title={label}
          aria-label={`${label}: ${entry.name}`}>
          <MenuIcon />
        </Button>
      }
    />
  )
}
