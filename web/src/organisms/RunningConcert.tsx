import { cn } from 'cn'
import { ChevronLeftIcon, ChevronRightIcon, PencilIcon } from 'lucide-react'
import { useState } from 'react'
import { Button } from '../atoms/button'
import { attempt } from '../lib/actions'
import { api, type Concerts } from '../lib/api'
import { pressButton } from '../lib/combinations'
import { findConcert, findCurrent, type Step } from '../lib/concerts'
import { formatNumber } from '../lib/format'
import { t } from '../lib/i18n'
import { useCombinations } from '../lib/queries'
import { ConfirmDialog } from './ConfirmDialog'

interface RunningConcertProps {
  all: Concerts
  isEditing: boolean
  onEdit: () => void
}

export const RunningConcert = ({ all, isEditing, onEdit }: RunningConcertProps) => {
  const { data: saved } = useCombinations()
  const [isEnding, setIsEnding] = useState(false)
  const found = findCurrent(all)
  const concert = findConcert(all, all.place?.concert)
  if (!found || !concert) return null

  const { current, previous, next } = found
  const place = (current ?? next)?.place
  const entryIndex = concert.program.findIndex(({ id }) => id === place?.entry)
  const findSaved = (number: number) => saved?.combinations.find(other => other.number === number)
  const isMissing = (number: number) => saved !== undefined && !findSaved(number)
  const describe = ({ section }: Step) => findSaved(section.number)?.name ?? (isMissing(section.number) ? t('section_empty') : '')

  return (
    <section data-running-concert className="mb-4 rounded-lg border bg-card">
      <div className="flex flex-wrap items-center gap-2 border-b py-2 pr-2 pl-4">
        <h2 className="mr-auto min-w-0 truncate font-semibold">{concert.name}</h2>
        <span className="text-sm text-muted-foreground tabular-nums">
          {t('concert_piece_fmt', { num: entryIndex + 1, count: concert.program.length })}
        </span>
        <Button
          variant="ghost"
          size="icon"
          title={t('concert_edit')}
          aria-label={t('concert_edit')}
          aria-pressed={isEditing}
          onClick={onEdit}>
          <PencilIcon />
        </Button>
        <Button variant="secondary" size="sm" onClick={() => setIsEnding(true)}>
          {t('concert_end')}
        </Button>
      </div>
      <div className="grid gap-4 p-4 sm:grid-cols-2">
        <div data-now className="min-w-0">
          <p className="text-xs font-bold tracking-wider text-primary uppercase">{t('concert_now')}</p>
          {current ? (
            <>
              <p className="truncate text-muted-foreground">{current.piece.name}</p>
              <p className="flex items-baseline gap-3 text-3xl font-semibold">
                <span className="truncate">{current.section.name}</span>
                <span className="text-primary tabular-nums">{formatNumber(current.section.number)}</span>
              </p>
              <p className={cn('h-5 truncate text-sm text-muted-foreground', isMissing(current.section.number) && 'text-destructive')}>
                {describe(current)}
              </p>
            </>
          ) : (
            <p className="text-3xl font-semibold">—</p>
          )}
        </div>
        <div data-next className="min-w-0">
          <p className="text-xs font-bold tracking-wider text-muted-foreground uppercase">{t('combination_next')}</p>
          <p className="truncate text-muted-foreground">{next ? next.piece.name : t('concert_finish')}</p>
          {next && (
            <>
              <p className="flex items-baseline gap-3 text-xl font-semibold">
                <span className="truncate">{next.section.name}</span>
                <span className="tabular-nums">{formatNumber(next.section.number)}</span>
              </p>
              <p className={cn('truncate text-sm text-muted-foreground', isMissing(next.section.number) && 'text-destructive')}>
                {describe(next)}
              </p>
            </>
          )}
        </div>
      </div>
      <div className="flex gap-2 px-4 pb-4">
        <Button variant="secondary" className="h-16 flex-1" disabled={!previous} onClick={() => pressButton({ kind: 'previous' })}>
          <ChevronLeftIcon className="size-6" />
          <span className="max-sm:sr-only">{t('combination_previous')}</span>
        </Button>
        <Button className="h-16 flex-3 text-lg" disabled={!next} onClick={() => pressButton({ kind: 'next' })}>
          {t('combination_next')}
          <ChevronRightIcon className="size-6" />
        </Button>
      </div>
      <ol className="divide-y border-t">
        {concert.program.map((entry, index) => {
          const piece = all.pieces.find(({ id }) => id === entry.piece)
          const isCurrent = index === entryIndex
          return (
            <li key={entry.id} className={cn('px-4 py-3', isCurrent && 'bg-secondary')}>
              <p className="mb-1.5 font-semibold">
                <span className="mr-2 text-muted-foreground tabular-nums">{index + 1}</span>
                {piece?.name}
              </p>
              <div className="flex flex-wrap gap-1.5 empty:hidden">
                {piece?.sections.map(({ id, name, number }) => {
                  const isNow = isCurrent && id === current?.place.section
                  return (
                    <Button
                      key={id}
                      variant={isNow ? 'default' : 'outline'}
                      aria-current={isNow ? 'step' : undefined}
                      title={isMissing(number) ? t('section_empty') : findSaved(number)?.name}
                      className={cn('max-w-full', isMissing(number) && 'border-dashed border-destructive!')}
                      onClick={() =>
                        void attempt(() => api.goToSection({ concert: concert.id, entry: entry.id, section: id }), 'err_update_fmt')
                      }>
                      <span className="truncate">{name}</span>
                      <span className="tabular-nums opacity-70">{formatNumber(number)}</span>
                    </Button>
                  )
                })}
              </div>
            </li>
          )
        })}
      </ol>
      {isEnding && (
        <ConfirmDialog
          question={`${t('concert_end')}: ${concert.name}`}
          confirmLabel={t('concert_end')}
          onConfirm={() => void attempt(api.endConcert, 'err_update_fmt')}
          onClose={() => setIsEnding(false)}
        />
      )}
    </section>
  )
}
