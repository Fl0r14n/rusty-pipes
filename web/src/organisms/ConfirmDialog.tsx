import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle
} from '../atoms/alert-dialog'
import { t } from '../lib/i18n'

interface ConfirmDialogProps {
  question: string
  details?: string
  confirmLabel: string
  onConfirm: () => void
  onClose: () => void
}

export const ConfirmDialog = ({ question, details, confirmLabel, onConfirm, onClose }: ConfirmDialogProps) => {
  return (
    <AlertDialog open onOpenChange={onClose}>
      <AlertDialogContent {...(!details && { 'aria-describedby': undefined })}>
        <AlertDialogHeader>
          <AlertDialogTitle>{question}</AlertDialogTitle>
          {details && <AlertDialogDescription>{details}</AlertDialogDescription>}
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>{t('modal_btn_cancel')}</AlertDialogCancel>
          <AlertDialogAction onClick={onConfirm}>{confirmLabel}</AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}
