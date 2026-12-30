import { cn } from 'cn'
import { PencilIcon, PlusIcon } from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { Button } from '../atoms/button'
import { t } from '../lib/i18n'
import { NameDialog } from './NameDialog'
import { SetButton } from './SetButton'

const MAX_COUNT = 20
const USUAL_COUNT = 8

interface ButtonRowProps {
  title: string
  addLabel: string
  count: number
  className?: string
  /** Stands above the buttons, with the edit button beside it */
  heading?: ReactNode
  /** Returns whether it was saved */
  onCount: (count: number) => Promise<boolean>
  toTile: (number: number) => ReactNode
}

export const ButtonRow = ({ title, addLabel, count, className, heading, onCount, toTile }: ButtonRowProps) => {
  const [isEditing, setIsEditing] = useState(false)
  const edit = () => setIsEditing(true)
  const editButton =
    count === 0 ? (
      <Button variant="ghost" size="sm" className="text-muted-foreground" onClick={edit}>
        <PlusIcon />
        {addLabel}
      </Button>
    ) : (
      <Button
        variant="ghost"
        size="icon"
        className="text-muted-foreground"
        title={t('button_count')}
        aria-label={t('button_count')}
        onClick={edit}>
        <PencilIcon />
      </Button>
    )
  const tiles = count > 0 && (
    <div className="flex flex-1 items-center gap-3">
      <SetButton />
      <div data-tiles className={cn('flex flex-1 flex-wrap justify-center gap-1.5', className)}>
        {Array.from({ length: count }, (_, i) => toTile(i + 1))}
      </div>
    </div>
  )
  return (
    <>
      {heading ? (
        <>
          <div className="flex items-center justify-between gap-3 py-1.5 pr-2 pl-4">
            {heading}
            {editButton}
          </div>
          {tiles && <div className="px-4 pt-1 pb-3">{tiles}</div>}
        </>
      ) : (
        <div className="flex items-center justify-center gap-1.5">
          {tiles}
          {editButton}
        </div>
      )}
      {isEditing && (
        <NameDialog
          title={title}
          description={t('button_count')}
          name={String(count || USUAL_COUNT)}
          placeholder={t('button_count')}
          numberRange={{ min: 0, max: MAX_COUNT }}
          onSave={typed => onCount(Number(typed))}
          onClose={() => setIsEditing(false)}
        />
      )}
    </>
  )
}
