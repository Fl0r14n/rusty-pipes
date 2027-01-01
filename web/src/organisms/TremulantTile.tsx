import { useState } from 'react'
import { Tile } from '../atoms/Tile'
import { attempt } from '../lib/actions'
import { api, type Tremulant } from '../lib/api'
import { sendCommand, startLearning } from '../lib/connection'
import { t } from '../lib/i18n'
import { patch, refresh } from '../lib/queries'
import { ActionDialog } from './ActionDialog'

const setTremulant = async (id: string, active: boolean) => {
  patch<Tremulant[]>('tremulants', tremulants => tremulants.map(tremulant => (tremulant.id === id ? { ...tremulant, active } : tremulant)))
  if (sendCommand({ type: 'SetTremulant', id, active })) return
  const worked = await attempt(() => api.setTremulant(id, active), 'err_tremulant_fmt')
  if (!worked) await refresh('tremulants')
}

export const TremulantTile = ({ tremulant }: { tremulant: Tremulant }) => {
  const { id, active } = tremulant
  const name = tremulant.name || id
  const [isOpen, setIsOpen] = useState(false)
  const learn = (is_enable: boolean) => void startLearning({ target: 'tremulant', tremulant_id: id, is_enable })
  return (
    <>
      <Tile
        active={active}
        title={name}
        className="px-4 py-2 text-sm"
        onTap={() => void setTremulant(id, !active)}
        onLongPress={() => setIsOpen(true)}>
        {name}
      </Tile>
      {isOpen && (
        <ActionDialog
          title={name}
          onClose={() => setIsOpen(false)}
          actions={[
            { label: t('trem_action_learn_enable'), onSelect: () => learn(true) },
            { label: t('trem_action_learn_disable'), onSelect: () => learn(false) },
            {
              label: t('trem_action_clear'),
              variant: 'destructive',
              onSelect: () => void attempt(() => api.clearTremulantBinding(id), 'err_clear_fmt', t('toast_cleared_tremulant_fmt', { name }))
            }
          ]}
        />
      )}
    </>
  )
}
