import { useState } from 'react'
import { Button } from '../atoms/button'
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '../atoms/dialog'
import { Tile } from '../atoms/Tile'
import { attempt } from '../lib/actions'
import { api, type Keyboard } from '../lib/api'
import { listColumns, listDivisions, stopName } from '../lib/format'
import { t } from '../lib/i18n'
import { useStops } from '../lib/queries'

interface ChooseStopsDialogProps {
  manual: Pick<Keyboard, 'name' | 'channel' | 'picked_stops'>
  onClose: () => void
}

export const ChooseStopsDialog = ({ manual, onClose }: ChooseStopsDialogProps) => {
  const { data: stops = [] } = useStops()
  const [picked, setPicked] = useState(manual.picked_stops)
  const toggle = (index: number) =>
    setPicked(indices => (indices.includes(index) ? indices.filter(other => other !== index) : [...indices, index]))
  const save = async () => {
    if (await attempt(() => api.changeManual(manual.channel, { stops: picked }), 'err_save_fmt')) onClose()
  }
  return (
    <Dialog open onOpenChange={onClose}>
      <DialogContent showCloseButton={false} className="flex max-h-[90dvh] flex-col sm:max-w-3xl">
        <DialogHeader>
          <DialogTitle>{manual.name}</DialogTitle>
          <DialogDescription>{t('stops_choose')}</DialogDescription>
        </DialogHeader>
        <div className="-mr-3 flex min-h-0 flex-col gap-4 overflow-y-auto pr-3">
          {listDivisions(stops, []).map(({ name, stops: group }) => (
            <section key={name}>
              <h3 className="mb-2 text-sm font-semibold text-primary">{name}</h3>
              <div className="grid grid-cols-2 gap-1.5 sm:grid-cols-3">
                {listColumns(group)
                  .flat()
                  .map(stop => (
                    <Tile
                      key={stop.index}
                      active={picked.includes(stop.index)}
                      title={stop.name}
                      className="truncate rounded-md px-3 py-2 text-sm aria-[pressed=false]:bg-secondary"
                      onTap={() => toggle(stop.index)}
                      onLongPress={() => toggle(stop.index)}>
                      {stopName(stop)}
                    </Tile>
                  ))}
              </div>
            </section>
          ))}
        </div>
        <DialogFooter>
          <DialogClose asChild>
            <Button variant="ghost">{t('modal_btn_cancel')}</Button>
          </DialogClose>
          <Button onClick={() => void save()}>{t('modal_btn_save')}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
