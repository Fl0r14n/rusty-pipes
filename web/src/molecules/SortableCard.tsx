import { useSortable } from '@dnd-kit/react/sortable'
import { DragHandle } from './DragHandle'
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
      handle={<DragHandle ref={handleRef} label={label} name={entry.name} />}
    />
  )
}
