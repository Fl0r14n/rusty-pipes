import { Button } from '../atoms/button'
import { Dialog, DialogClose, DialogContent, DialogFooter, DialogHeader, DialogTitle } from '../atoms/dialog'
import { t } from '../lib/i18n'
import { useEnclosures } from '../lib/queries'
import { CrescendoTable } from './CrescendoTable'
import { SwellPedal } from './SwellPedal'

interface CrescendoDialogProps {
  id: string
  onClose: () => void
}

export const CrescendoDialog = ({ id, onClose }: CrescendoDialogProps) => {
  const { data: enclosures = [] } = useEnclosures()
  const enclosure = enclosures.find(other => other.id === id)
  if (!enclosure?.crescendo) return null
  return (
    <Dialog open onOpenChange={onClose}>
      <DialogContent
        aria-describedby={undefined}
        showCloseButton={false}
        className="flex bg-card max-h-[95dvh] flex-col sm:w-fit sm:max-w-[95vw]">
        <DialogHeader>
          <DialogTitle>{enclosure.label}</DialogTitle>
        </DialogHeader>
        <SwellPedal enclosure={enclosure} isLabeled={false} />
        <CrescendoTable enclosure={enclosure} crescendo={enclosure.crescendo} />
        <DialogFooter>
          <DialogClose asChild>
            <Button variant="outline">{t('modal_btn_close')}</Button>
          </DialogClose>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
