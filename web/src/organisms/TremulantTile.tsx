import { useState } from 'react'
import { Tile } from '../atoms/Tile'
import { attempt } from '../lib/actions'
import { api, type Tremulant } from '../lib/api'
import { sendCommand } from '../lib/connection'
import { patch, refresh } from '../lib/queries'
import { ControlDialog } from './ControlDialog'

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
      {isOpen && <ControlDialog control={{ kind: 'tremulant', id }} title={name} onClose={() => setIsOpen(false)} />}
    </>
  )
}
