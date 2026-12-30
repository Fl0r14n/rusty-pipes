import { useSortable } from '@dnd-kit/react/sortable'
import { cn } from 'cn'
import { XIcon } from 'lucide-react'
import { Button } from '../atoms/button'
import { Input } from '../atoms/input'
import { t } from '../lib/i18n'
import { DragHandle } from '../molecules/DragHandle'

export interface EditedSection {
  /** Also differs between new ones */
  key: number
  id: number
  name: string
  /** As typed */
  number: string
}

interface SectionRowProps {
  section: EditedSection
  index: number
  isSaved: boolean
  onChange: (section: EditedSection) => void
  onRemove: () => void
}

export const SectionRow = ({ section, index, isSaved, onChange, onRemove }: SectionRowProps) => {
  const { ref, handleRef, isDragging } = useSortable({ id: section.key, index })
  return (
    <li ref={ref} data-section className={cn('rounded-md bg-background', isDragging && 'shadow-xl ring-1')}>
      <div className="flex items-center gap-1.5">
        <Input
          value={section.name}
          maxLength={60}
          aria-label={t('section_name')}
          onChange={event => onChange({ ...section, name: event.target.value })}
        />
        <Input
          value={section.number}
          inputMode="numeric"
          maxLength={3}
          aria-label={t('section_number')}
          title={isSaved ? undefined : t('section_empty')}
          className={cn('w-16 shrink-0 text-center tabular-nums', !isSaved && 'border-dashed border-destructive!')}
          onChange={event => onChange({ ...section, number: event.target.value.replaceAll(/\D/g, '') })}
        />
        <Button type="button" variant="ghost" size="icon" title={t('section_remove')} aria-label={t('section_remove')} onClick={onRemove}>
          <XIcon />
        </Button>
        <DragHandle ref={handleRef} label={t('manual_move')} name={section.name} />
      </div>
    </li>
  )
}
