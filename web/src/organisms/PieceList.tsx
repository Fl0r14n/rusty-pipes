import { PlusIcon, Trash2Icon } from 'lucide-react'
import { useState } from 'react'
import { Button } from '../atoms/button'
import { attempt } from '../lib/actions'
import { api, type Concerts, type Piece } from '../lib/api'
import { describeSections } from '../lib/format'
import { t } from '../lib/i18n'
import { ConfirmDialog } from './ConfirmDialog'
import { EntryList } from './EntryList'
import { PieceDialog } from './PieceDialog'

export const PieceList = ({ pieces }: Pick<Concerts, 'pieces'>) => {
  const [edited, setEdited] = useState<Piece | 'new'>()
  const [unwanted, setUnwanted] = useState<Piece>()
  return (
    <>
      <EntryList
        entries={pieces.map(piece => ({
          id: piece.id,
          name: piece.name,
          detail: describeSections(piece),
          onSelect: () => setEdited(piece),
          tool: (
            <Button
              variant="ghost"
              size="icon"
              title={t('piece_delete')}
              aria-label={`${t('piece_delete')}: ${piece.name}`}
              onClick={() => setUnwanted(piece)}>
              <Trash2Icon />
            </Button>
          )
        }))}
        header={
          <div className="py-1.5 pr-2 pl-4">
            <div className="flex flex-wrap items-center justify-between gap-x-1">
              <h2 className="py-1.5 font-semibold">{t('pieces')}</h2>
              <Button variant="ghost" size="sm" className="text-muted-foreground" onClick={() => setEdited('new')}>
                <PlusIcon />
                {t('piece_new')}
              </Button>
            </div>
            <p className="pr-2 pb-1.5 text-sm text-muted-foreground">{t('pieces_hint')}</p>
          </div>
        }
      />
      {edited && <PieceDialog piece={edited === 'new' ? undefined : edited} onClose={() => setEdited(undefined)} />}
      {unwanted && (
        <ConfirmDialog
          question={`${t('piece_delete')}: ${unwanted.name}`}
          details={t('piece_delete_hint')}
          confirmLabel={t('piece_delete')}
          onConfirm={() => void attempt(() => api.removePiece(unwanted.id), 'err_update_fmt')}
          onClose={() => setUnwanted(undefined)}
        />
      )}
    </>
  )
}
