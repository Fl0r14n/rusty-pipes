import { cn } from 'cn'
import { PlusIcon } from 'lucide-react'
import { useState } from 'react'
import { Button } from '../atoms/button'
import { attempt } from '../lib/actions'
import { api, type Concerts } from '../lib/api'
import { t } from '../lib/i18n'
import { ConcertCard } from './ConcertCard'
import { NameDialog } from './NameDialog'
import { PieceList } from './PieceList'
import { RunningConcert } from './RunningConcert'

export const ConcertSection = ({ all }: { all: Concerts }) => {
  const { concerts, pieces, place } = all
  const [isNaming, setIsNaming] = useState(false)
  const [isEditing, setIsEditing] = useState(false)
  /** Null for none, undefined for the one that is most likely wanted */
  const [chosen, setChosen] = useState<number | null>()
  const open = chosen === undefined ? (place?.concert ?? concerts.at(-1)?.id) : chosen
  const add = (name: string) =>
    attempt(async () => {
      const { id } = await api.addConcert(name)
      setChosen(id)
    }, 'err_save_fmt')
  return (
    <>
      {place && <RunningConcert all={all} isEditing={isEditing} onEdit={() => setIsEditing(!isEditing)} />}
      {/* Only hidden, so that nobody loses what they type when someone else starts the concert */}
      <div data-concert-lists className={cn('flex flex-col gap-6', place && !isEditing && 'hidden')}>
        <div className="flex flex-col gap-2">
          <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-1">
            <div>
              <h2 className="text-lg font-semibold">{t('concerts')}</h2>
              <p className="text-sm text-muted-foreground">{t('concerts_hint')}</p>
            </div>
            <Button variant="secondary" onClick={() => setIsNaming(true)}>
              <PlusIcon />
              {t('concert_add')}
            </Button>
          </div>
          {concerts.map(concert => (
            <ConcertCard
              key={concert.id}
              concert={concert}
              all={all}
              isOpen={concert.id === open}
              onToggle={() => setChosen(concert.id === open ? null : concert.id)}
            />
          ))}
        </div>
        <PieceList pieces={pieces} />
      </div>
      {isNaming && (
        <NameDialog
          title={t('concert_add')}
          description={t('concerts_hint')}
          name=""
          placeholder={t('concert_name')}
          onSave={add}
          onClose={() => setIsNaming(false)}
        />
      )}
    </>
  )
}
