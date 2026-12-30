import { cn } from 'cn'
import type { ReactNode } from 'react'
import { Empty } from '../atoms/Empty'
import { moveItem } from '../lib/concerts'
import { type Entry, EntryCard } from '../molecules/EntryCard'
import { SortableCard } from '../molecules/SortableCard'
import { SortableList } from '../molecules/SortableList'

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
    <SortableList
      onMove={(from, to) =>
        sorting.onOrder(
          moveItem(
            (entries ?? []).map(({ id }) => id),
            from,
            to
          )
        )
      }>
      {list}
    </SortableList>
  ) : (
    list
  )
  if (!isGrouped) return sortable
  return (
    <div className="divide-y rounded-lg border bg-card">
      {header}
      {entries?.length ? sortable : null}
    </div>
  )
}
