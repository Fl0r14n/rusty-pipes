import { PlusIcon } from 'lucide-react'
import { useState } from 'react'
import { Button } from '../atoms/button'
import { attempt } from '../lib/actions'
import { api } from '../lib/api'
import { t } from '../lib/i18n'
import { ChooseStepsDialog } from './ChooseStepsDialog'
import { NameDialog } from './NameDialog'

export const AddPedal = () => {
  const [isNaming, setIsNaming] = useState(false)
  const [added, setAdded] = useState<{ id: string; name: string }>()
  const add = (name: string) =>
    attempt(async () => {
      const { id } = await api.addPedal(name)
      setAdded({ id, name })
    }, 'err_save_fmt')
  return (
    <>
      <Button variant="ghost" size="sm" className="text-muted-foreground" onClick={() => setIsNaming(true)}>
        <PlusIcon />
        {t('pedal_add')}
      </Button>
      {isNaming && (
        <NameDialog
          title={t('pedal_add')}
          description={t('pedal_add_hint')}
          name={t('crescendo')}
          placeholder={t('crescendo')}
          onSave={add}
          onClose={() => setIsNaming(false)}
        />
      )}
      {added && <ChooseStepsDialog pedal={{ ...added, steps: [] }} onClose={() => setAdded(undefined)} />}
    </>
  )
}
