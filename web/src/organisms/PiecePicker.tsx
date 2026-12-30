import { cn } from 'cn'
import { PlusIcon } from 'lucide-react'
import { useState } from 'react'
import { Button } from '../atoms/button'
import type { Piece } from '../lib/api'
import { t } from '../lib/i18n'
import { ActionDialog } from './ActionDialog'
import { PieceDialog } from './PieceDialog'

interface PiecePickerProps {
  pieces: Piece[]
  /** Without the button. What is typed in the dialog stays. */
  isHidden: boolean
  onPick: (id: number) => Promise<unknown>
}

/** Links a piece to a concert, one that exists or a new one */
export const PiecePicker = ({ pieces, isHidden, onPick }: PiecePickerProps) => {
  const [dialog, setDialog] = useState<'pick' | 'new'>()
  const close = () => setDialog(undefined)
  return (
    <>
      <Button
        variant="ghost"
        size="sm"
        className={cn('text-muted-foreground', isHidden && 'hidden')}
        onClick={() => setDialog(pieces.length > 0 ? 'pick' : 'new')}>
        <PlusIcon />
        {t('piece_add')}
      </Button>
      {dialog === 'pick' && (
        <ActionDialog
          title={t('piece_add')}
          onClose={close}
          actions={[
            { label: t('piece_new'), onSelect: () => setDialog('new') },
            ...pieces.map(({ id, name }) => ({ label: name, onSelect: () => void onPick(id) }))
          ]}
        />
      )}
      {dialog === 'new' && <PieceDialog onAdded={onPick} onClose={close} />}
    </>
  )
}
