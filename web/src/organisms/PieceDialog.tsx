import { useRef, useState } from 'react'
import { Button } from '../atoms/button'
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '../atoms/dialog'
import { Input } from '../atoms/input'
import { attempt } from '../lib/actions'
import { api, type Piece, type PieceSection } from '../lib/api'
import { addSections, moveItem, parseNumbers } from '../lib/concerts'
import { formatNumber } from '../lib/format'
import { t } from '../lib/i18n'
import { useCombinations } from '../lib/queries'
import { SortableList } from '../molecules/SortableList'
import { type EditedSection, SectionRow } from './SectionRow'

interface PieceDialogProps {
  /** Or else a new one */
  piece?: Piece | undefined
  onAdded?: ((id: number) => Promise<unknown>) | undefined
  onClose: () => void
}

let lastKey = 0
const toEdited = ({ id, name, number }: PieceSection): EditedSection => ({ key: ++lastKey, id, name, number: formatNumber(number) })
const toSection = ({ id, name, number }: EditedSection) => ({ id, name, number: Number(number) })

export const PieceDialog = ({ piece, onAdded, onClose }: PieceDialogProps) => {
  const { data: saved } = useCombinations()
  const [name, setName] = useState(piece?.name ?? '')
  const [sections, setSections] = useState(() => (piece?.sections ?? []).map(toEdited))
  const [typed, setTyped] = useState('')
  const isDragging = useRef(false)
  const numbers = parseNumbers(typed)
  const isValid = name.trim() !== '' && sections.every(({ number }) => number !== '') && (typed.trim() === '' || numbers !== undefined)

  const withTyped = () => {
    const added = addSections(sections.map(toSection), numbers ?? []).slice(sections.length)
    return [...sections, ...added.map(toEdited)]
  }
  const add = () => {
    if (!numbers) return
    setSections(withTyped())
    setTyped('')
  }
  const save = async () => {
    const change = { name: name.trim(), sections: withTyped().map(toSection) }
    const isDone = await attempt(async () => {
      if (piece) return api.changePiece(piece.id, change)
      const { id } = await api.addPiece(change)
      return onAdded?.(id)
    }, 'err_save_fmt')
    if (isDone) onClose()
  }

  return (
    <Dialog open onOpenChange={onClose}>
      <DialogContent
        showCloseButton={false}
        className="max-h-[calc(100dvh-2rem)] overflow-y-auto sm:max-w-md"
        onEscapeKeyDown={event => {
          // Escape then only ends the drag
          if (isDragging.current) event.preventDefault()
        }}>
        <DialogHeader>
          <DialogTitle>{piece?.name ?? t('piece_new')}</DialogTitle>
          <DialogDescription>{t('pieces_hint')}</DialogDescription>
        </DialogHeader>
        <form
          className="contents"
          onSubmit={event => {
            event.preventDefault()
            if (isValid) void save()
          }}>
          <Input
            value={name}
            maxLength={100}
            placeholder={t('piece_name')}
            aria-label={t('piece_name')}
            onChange={event => setName(event.target.value)}
          />
          <h3 className="font-semibold">{t('sections')}</h3>
          <SortableList onMove={(from, to) => setSections(moveItem(sections, from, to))} onDragging={is => (isDragging.current = is)}>
            <ul className="flex flex-col gap-1.5 empty:hidden">
              {sections.map((section, index) => (
                <SectionRow
                  key={section.key}
                  section={section}
                  index={index}
                  isSaved={saved?.combinations.some(({ number }) => number === Number(section.number)) ?? true}
                  onChange={changed => setSections(sections.map(other => (other.key === changed.key ? changed : other)))}
                  onRemove={() => setSections(sections.filter(({ key }) => key !== section.key))}
                />
              ))}
            </ul>
          </SortableList>
          <div>
            <div className="flex gap-1.5">
              <Input
                value={typed}
                placeholder="100-107"
                aria-label={t('sections_add')}
                aria-invalid={typed.trim() !== '' && !numbers}
                onChange={event => setTyped(event.target.value)}
                onKeyDown={event => {
                  if (event.key !== 'Enter' || typed.trim() === '') return
                  event.preventDefault()
                  add()
                }}
              />
              <Button type="button" variant="secondary" disabled={!numbers} onClick={add}>
                {t('sections_add')}
              </Button>
            </div>
            <p className="mt-1.5 text-sm text-muted-foreground">{t('sections_hint')}</p>
          </div>
          <DialogFooter>
            <DialogClose asChild>
              <Button variant="ghost">{t('modal_btn_cancel')}</Button>
            </DialogClose>
            <Button type="submit" disabled={!isValid}>
              {t('modal_btn_save')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
