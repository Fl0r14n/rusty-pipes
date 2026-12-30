import { DragDropProvider, KeyboardSensor, PointerSensor } from '@dnd-kit/react'
import { isSortable } from '@dnd-kit/react/sortable'
import { cn } from 'cn'
import type { ReactNode } from 'react'
import { Empty } from '../atoms/Empty'
import { type Entry, EntryCard } from '../molecules/EntryCard'
import { SortableCard } from '../molecules/SortableCard'

interface EntryListProps<Id extends string | number> {
  entries?: Entry<Id>[] | undefined
  empty?: ReactNode
  /** Side by side, except on a phone held upright */
  isRow?: boolean
  /** Above the entries, which are then all in one card */
  header?: ReactNode
  /** Entries get a handle to drag them */
  sorting?: { label: string; onOrder: (ids: Id[]) => void } | undefined
}

// Only the handles can be dragged, so that a finger doesn't have to rest on them first
const SENSORS = [PointerSensor.configure({ activationConstraints: () => undefined }), KeyboardSensor]

export const EntryList = <Id extends string | number>({ entries, empty, isRow, header, sorting }: EntryListProps<Id>) => {
  if (entries?.length === 0 && empty) return <Empty>{empty}</Empty>
  if (!entries?.length && !header) return null

  const isGrouped = header !== undefined
  const list = (
    <ul
      className={cn(
        'flex flex-col',
        isGrouped ? 'divide-y' : 'gap-2',
        isRow && 'sm:flex-row',
        isRow && isGrouped && 'sm:divide-x sm:divide-y-0'
      )}>
      {entries?.map((entry, index) =>
        sorting ? (
          <SortableCard key={entry.id} entry={entry} index={index} label={sorting.label} isGrouped={isGrouped} />
        ) : (
          <EntryCard key={entry.id} entry={entry} isGrouped={isGrouped} />
        )
      )}
    </ul>
  )
  const sortable = sorting ? (
    <DragDropProvider
      sensors={SENSORS}
      onDragEnd={({ operation: { source }, canceled }) => {
        if (canceled || !isSortable(source) || source.index === source.initialIndex) return
        const ids = (entries ?? []).map(({ id }) => id)
        const moved = ids[source.initialIndex]
        if (moved !== undefined) sorting.onOrder(ids.toSpliced(source.initialIndex, 1).toSpliced(source.index, 0, moved))
      }}>
      {list}
    </DragDropProvider>
  ) : (
    list
  )
  if (!isGrouped) return sortable
  return (
    <div className="divide-y rounded-lg border bg-card">
      {header}
      {sortable}
    </div>
  )
}
