import { ChevronDownIcon, ChevronRightIcon, PencilIcon, PlayIcon, Trash2Icon } from 'lucide-react'
import { useState } from 'react'
import { Button } from '../atoms/button'
import { attempt } from '../lib/actions'
import { api, type Concert, type Concerts, type Piece, type ProgramEntry } from '../lib/api'
import { listSteps } from '../lib/concerts'
import { describeSections } from '../lib/format'
import { t } from '../lib/i18n'
import { patch, refresh } from '../lib/queries'
import { ConfirmDialog } from './ConfirmDialog'
import { EntryList } from './EntryList'
import { NameDialog } from './NameDialog'
import { PieceDialog } from './PieceDialog'
import { PiecePicker } from './PiecePicker'

interface ConcertCardProps {
  concert: Concert
  all: Concerts
  isOpen: boolean
  onToggle: () => void
}

const changeProgram = async (concert: Concert, program: ProgramEntry[]) => {
  const changed = { ...concert, program }
  patch<Concerts>('concerts', all => ({ ...all, concerts: all.concerts.map(other => (other.id === concert.id ? changed : other)) }))
  const isSaved = await attempt(() => api.changeConcert(changed), 'err_save_fmt')
  if (!isSaved) await refresh('concerts')
  return isSaved
}

export const ConcertCard = ({ concert, all, isOpen, onToggle }: ConcertCardProps) => {
  const [dialog, setDialog] = useState<'name' | 'delete' | Piece>()
  const { id, name, program } = concert
  const isRunning = all.place?.concert === id
  const close = () => setDialog(undefined)
  const linked = program.flatMap(entry => {
    const piece = all.pieces.find(other => other.id === entry.piece)
    return piece ? [{ entry, piece }] : []
  })
  const Chevron = isOpen ? ChevronDownIcon : ChevronRightIcon
  return (
    <div data-concert={id}>
      <EntryList
        entries={
          isOpen
            ? linked.map(({ entry, piece }) => ({
                id: entry.id,
                name: piece.name,
                detail: describeSections(piece),
                onSelect: () => setDialog(piece),
                removal: {
                  label: t('piece_unlink'),
                  onRemove: () =>
                    void changeProgram(
                      concert,
                      program.filter(other => other !== entry)
                    )
                }
              }))
            : []
        }
        sorting={
          program.length > 1
            ? {
                label: t('manual_move'),
                onOrder: ids =>
                  void changeProgram(
                    concert,
                    ids.flatMap(id => program.find(entry => entry.id === id) ?? [])
                  )
              }
            : undefined
        }
        header={
          <div className="flex flex-wrap items-center justify-end gap-x-1 py-1.5 pr-2 pl-2">
            <button type="button" aria-expanded={isOpen} className="mr-auto flex min-w-0 items-center gap-2 py-1.5" onClick={onToggle}>
              <Chevron className="size-4 shrink-0 text-muted-foreground" />
              <span className="truncate font-semibold">{name}</span>
            </button>
            <PiecePicker pieces={all.pieces} isHidden={!isOpen} onPick={piece => changeProgram(concert, [...program, { id: 0, piece }])} />
            <Button variant="ghost" size="icon" title={t('concert_name')} aria-label={t('concert_name')} onClick={() => setDialog('name')}>
              <PencilIcon />
            </Button>
            <Button
              variant="ghost"
              size="icon"
              title={t('concert_delete')}
              aria-label={t('concert_delete')}
              onClick={() => setDialog('delete')}>
              <Trash2Icon />
            </Button>
            {!isRunning && (
              <Button
                size="sm"
                disabled={listSteps(all, id).length === 0}
                onClick={() => void attempt(() => api.startConcert(id), 'err_update_fmt')}>
                <PlayIcon />
                {t('concert_start')}
              </Button>
            )}
          </div>
        }
      />
      {dialog === 'name' && (
        <NameDialog
          title={t('concert_name')}
          description={name}
          name={name}
          placeholder={t('concert_name')}
          onSave={typed => attempt(() => api.changeConcert({ ...concert, name: typed }), 'err_save_fmt')}
          onClose={close}
        />
      )}
      {dialog === 'delete' && (
        <ConfirmDialog
          question={`${t('concert_delete')}: ${name}`}
          details={t('concert_delete_hint')}
          confirmLabel={t('concert_delete')}
          onConfirm={() => void attempt(() => api.removeConcert(id), 'err_update_fmt')}
          onClose={close}
        />
      )}
      {typeof dialog === 'object' && <PieceDialog piece={dialog} onClose={close} />}
    </div>
  )
}
