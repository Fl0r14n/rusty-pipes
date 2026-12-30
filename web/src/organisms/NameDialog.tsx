import { useState } from 'react'
import { Button } from '../atoms/button'
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '../atoms/dialog'
import { Input } from '../atoms/input'
import { t } from '../lib/i18n'

interface NameDialogProps {
  title: string
  description: string
  name: string
  placeholder: string
  canBeEmpty?: boolean
  /** Asks for a whole number instead */
  numberRange?: { min: number; max: number }
  /** Returns whether it was saved */
  onSave: (name: string) => Promise<boolean>
  onClose: () => void
}

export const NameDialog = ({
  title,
  description,
  name,
  placeholder,
  canBeEmpty = false,
  numberRange,
  onSave,
  onClose
}: NameDialogProps) => {
  const [typed, setTyped] = useState(name)
  const save = async () => {
    if (await onSave(typed.trim())) onClose()
  }
  return (
    <Dialog open onOpenChange={onClose}>
      <DialogContent showCloseButton={false} className="sm:max-w-sm">
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>{description}</DialogDescription>
        </DialogHeader>
        <form
          className="contents"
          onSubmit={event => {
            event.preventDefault()
            void save()
          }}>
          <Input
            {...(numberRange ? { type: 'number', step: 1, ...numberRange } : { maxLength: 60 })}
            value={typed}
            placeholder={placeholder}
            aria-label={placeholder}
            onChange={event => setTyped(event.target.value)}
          />
          <DialogFooter>
            <DialogClose asChild>
              <Button variant="ghost">{t('modal_btn_cancel')}</Button>
            </DialogClose>
            <Button type="submit" disabled={!canBeEmpty && !typed.trim()}>
              {t('modal_btn_save')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
