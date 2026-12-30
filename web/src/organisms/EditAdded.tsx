import { PencilIcon } from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { Button } from '../atoms/button'
import { t } from '../lib/i18n'
import { ActionDialog } from './ActionDialog'
import { ConfirmDialog } from './ConfirmDialog'
import { NameDialog } from './NameDialog'

interface EditAddedProps {
  name: string
  label: string
  chooseLabel: string
  removeLabel: string
  removeHint: string
  /** The dialog behind `chooseLabel` */
  toChooser: (onClose: () => void) => ReactNode
  /** Returns whether it was saved */
  onRename: (name: string) => Promise<boolean>
  onRemove: () => void
}

/** The pencil of a manual or pedal that the player has added, and what is behind it */
export const EditAdded = ({ name, label, chooseLabel, removeLabel, removeHint, toChooser, onRename, onRemove }: EditAddedProps) => {
  const [step, setStep] = useState<'menu' | 'choose' | 'name' | 'remove'>()
  const close = () => setStep(undefined)
  return (
    <>
      <Button variant="ghost" size="icon" title={label} aria-label={label} onClick={() => setStep('menu')}>
        <PencilIcon />
      </Button>
      {step === 'menu' && (
        <ActionDialog
          title={name}
          onClose={close}
          actions={[
            { label: chooseLabel, onSelect: () => setStep('choose') },
            { label: t('recording_rename'), onSelect: () => setStep('name') },
            { label: removeLabel, variant: 'destructive', onSelect: () => setStep('remove') }
          ]}
        />
      )}
      {step === 'choose' && toChooser(close)}
      {step === 'name' && (
        <NameDialog title={t('recording_rename')} description={name} name={name} placeholder={name} onSave={onRename} onClose={close} />
      )}
      {step === 'remove' && (
        <ConfirmDialog
          question={`${removeLabel}: ${name}`}
          details={removeHint}
          confirmLabel={removeLabel}
          onConfirm={onRemove}
          onClose={close}
        />
      )}
    </>
  )
}
