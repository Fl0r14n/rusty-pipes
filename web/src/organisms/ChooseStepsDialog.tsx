import { useState } from 'react'
import { Button } from '../atoms/button'
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '../atoms/dialog'
import { Tile } from '../atoms/Tile'
import { attempt } from '../lib/actions'
import { api, type Enclosure } from '../lib/api'
import { formatNumber } from '../lib/format'
import { t } from '../lib/i18n'
import { useCombinations } from '../lib/queries'

interface ChooseStepsDialogProps {
  pedal: Pick<Enclosure, 'id' | 'name' | 'steps'>
  onClose: () => void
}

export const ChooseStepsDialog = ({ pedal, onClose }: ChooseStepsDialogProps) => {
  const { data: saved } = useCombinations()
  const combinations = saved?.combinations ?? []
  const [picked, setPicked] = useState(pedal.steps)
  // Deleted combinations can't be shown and would count as silent steps
  const steps = picked.filter(number => combinations.some(other => other.number === number))
  const toggle = (number: number) => setPicked(steps.includes(number) ? steps.filter(other => other !== number) : [...steps, number])
  const save = async () => {
    if (await attempt(() => api.changePedal(pedal.id, { steps }), 'err_save_fmt')) onClose()
  }
  return (
    <Dialog open onOpenChange={onClose}>
      <DialogContent showCloseButton={false} className="flex max-h-[90dvh] flex-col sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>{pedal.name}</DialogTitle>
          <DialogDescription>{t(combinations.length > 0 ? 'steps_hint' : 'steps_none')}</DialogDescription>
        </DialogHeader>
        <div className="-mr-3 grid min-h-0 grid-cols-2 gap-1.5 overflow-y-auto pr-3 sm:grid-cols-3">
          {combinations.map(({ number, name }) => {
            const step = steps.indexOf(number) + 1
            return (
              <Tile
                key={number}
                active={step > 0}
                title={name || formatNumber(number)}
                className="flex items-baseline gap-2 rounded-md px-3 py-2 text-sm aria-[pressed=false]:bg-secondary"
                onTap={() => toggle(number)}
                onLongPress={() => toggle(number)}>
                <span className="font-semibold tabular-nums">{formatNumber(number)}</span>
                <span className="min-w-0 flex-1 truncate text-xs">{name}</span>
                {step > 0 && <span className="rounded-full bg-background px-2 text-xs text-foreground tabular-nums">{step}</span>}
              </Tile>
            )
          })}
        </div>
        <DialogFooter>
          <DialogClose asChild>
            <Button variant="ghost">{t('modal_btn_cancel')}</Button>
          </DialogClose>
          {combinations.length > 0 && <Button onClick={() => void save()}>{t('modal_btn_save')}</Button>}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
