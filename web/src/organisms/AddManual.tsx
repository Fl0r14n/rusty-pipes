import { PlusIcon } from 'lucide-react'
import { useState } from 'react'
import { Button } from '../atoms/button'
import { attempt } from '../lib/actions'
import { api } from '../lib/api'
import { t } from '../lib/i18n'
import { ChooseStopsDialog } from './ChooseStopsDialog'
import { NameDialog } from './NameDialog'

export const AddManual = ({ manualCount }: { manualCount: number }) => {
  const [isNaming, setIsNaming] = useState(false)
  const [added, setAdded] = useState<{ name: string; channel: number }>()
  const add = (name: string) =>
    attempt(async () => {
      const { channel } = await api.addManual(name)
      setAdded({ name, channel })
    }, 'err_save_fmt')
  return (
    <>
      <Button variant="ghost" size="sm" className="text-muted-foreground" onClick={() => setIsNaming(true)}>
        <PlusIcon />
        {t('manual_add')}
      </Button>
      {isNaming && (
        <NameDialog
          title={t('manual_add')}
          description={t('manual_add_hint')}
          name={t('manual_name_fmt', { num: manualCount + 1 })}
          placeholder={t('manual_add')}
          onSave={add}
          onClose={() => setIsNaming(false)}
        />
      )}
      {added && <ChooseStopsDialog manual={{ ...added, picked_stops: [] }} onClose={() => setAdded(undefined)} />}
    </>
  )
}
