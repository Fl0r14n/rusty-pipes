import { findCurrent } from '../lib/concerts'
import { t } from '../lib/i18n'
import { useConcerts } from '../lib/queries'

/** Where the running concert is, for the other pages */
export const ConcertLine = ({ onSelect }: { onSelect: () => void }) => {
  const { data: all } = useConcerts()
  const found = all && findCurrent(all)
  if (!found) return null
  const { current, next } = found
  return (
    <button
      type="button"
      data-concert-line
      title={t('tab_concert')}
      className="mb-2 block w-full min-w-0 border-b pb-2 text-left text-sm hover:text-primary"
      onClick={onSelect}>
      <span className="block truncate font-semibold">{current ? `${current.piece.name} · ${current.section.name}` : '—'}</span>
      <span className="block truncate text-muted-foreground">
        {next
          ? `${t('combination_next')}: ${next.piece === current?.piece ? '' : `${next.piece.name} · `}${next.section.name}`
          : t('concert_finish')}
      </span>
    </button>
  )
}
