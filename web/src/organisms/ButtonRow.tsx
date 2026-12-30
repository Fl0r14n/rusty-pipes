import { cn } from 'cn'
import { PencilIcon, PlusIcon } from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { Button } from '../atoms/button'
import { t } from '../lib/i18n'
import { NameDialog } from './NameDialog'

const MAX_COUNT = 20
const USUAL_COUNT = 8

interface ButtonRowProps {
  title: string
  addLabel: string
  count: number
  className?: string
  /** Returns whether it was saved */
  onCount: (count: number) => Promise<boolean>
  toTile: (number: number) => ReactNode
}

export const ButtonRow = ({ title, addLabel, count, className, onCount, toTile }: ButtonRowProps) => {
  const [isEditing, setIsEditing] = useState(false)
  const edit = () => setIsEditing(true)
  return (
    <>
      {count === 0 ? (
        <Button variant="ghost" size="sm" className="text-muted-foreground" onClick={edit}>
          <PlusIcon />
          {addLabel}
        </Button>
      ) : (
        <div className="flex items-center gap-1.5">
          <div className={cn('flex flex-1 flex-wrap justify-center gap-1.5', className)}>
            {Array.from({ length: count }, (_, i) => toTile(i + 1))}
          </div>
          <Button
            variant="ghost"
            size="icon"
            className="text-muted-foreground"
            title={t('button_count')}
            aria-label={t('button_count')}
            onClick={edit}>
            <PencilIcon />
          </Button>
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
