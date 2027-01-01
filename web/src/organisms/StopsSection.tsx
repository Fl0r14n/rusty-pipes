import { cn } from 'cn'
import { PencilIcon, PlusIcon } from 'lucide-react'
import { useState } from 'react'
import { Button } from '../atoms/button'
import { Tile } from '../atoms/Tile'
import { attempt } from '../lib/actions'
import { api, type Coupler, type Keyboard, type Stop } from '../lib/api'
import { sendCommand, startLearning } from '../lib/connection'
import { listPlayed, stopKey } from '../lib/crescendo'
import { type Division, isStopOn, listColumns, listDivisions, stopName } from '../lib/format'
import { t } from '../lib/i18n'
import { patch, refresh, useCouplers, useEnclosures, useKeyboards, useStops, useTremulants } from '../lib/queries'
import { ActionDialog } from './ActionDialog'
import { ChooseStopsDialog } from './ChooseStopsDialog'
import { CrescendoCard } from './CrescendoCard'
import { LearnableButton } from './LearnableButton'
import { SwellPedal } from './SwellPedal'
import { TremulantTile } from './TremulantTile'

const setStop = async (stop: Stop, channel: number | null, active: boolean) => {
  const { index } = stop
  const switched = channel ?? stop.channel ?? 0
  const others = stop.active_channels.filter(other => other !== switched)
  const channels = active ? [...others, switched].sort((a, b) => a - b) : others

  patch<Stop[]>('stops', stops => stops.map(other => (other.index === index ? { ...other, active_channels: channels } : other)))
  if (sendCommand({ type: 'SetStop', index, active, channel })) return
  const save = () => (channel === null ? api.setStop(index, active) : api.setStopChannel(index, channel, active))
  if (!(await attempt(save, 'err_stop_toggle_fmt'))) await refresh('stops')
}

const setCoupler = async (id: string, active: boolean) => {
  patch<Coupler[]>('couplers', couplers => couplers.map(coupler => (coupler.id === id ? { ...coupler, active } : coupler)))
  if (sendCommand({ type: 'SetCoupler', id, active })) return
  if (!(await attempt(() => api.setCoupler(id, active), 'err_coupler_fmt'))) await refresh('couplers')
}

const CARD = 'rounded-lg border border-l-4 border-l-primary bg-card p-3.5'
/** By a crescendo pedal, whether it is on or not */
const PLAYED = 'border-shared inset-ring-1 inset-ring-shared'
const CARD_TITLE = 'mb-3 border-b pb-2 font-bold tracking-wide text-primary'

interface StopsSectionProps {
  /** Only for organs that don't list their keyboards */
  channel: number | null
}

export const StopsSection = ({ channel }: StopsSectionProps) => {
  const { data: stops = [] } = useStops()
  const { data: couplers = [] } = useCouplers()
  const { data: enclosures = [] } = useEnclosures()
  const { data: keyboards = [] } = useKeyboards()
  const { data: tremulants = [] } = useTremulants()
  const [selected, setSelected] = useState<{ stop: Stop; keyboard: string; channel: number }>()
  const [choosing, setChoosing] = useState<Keyboard>()
  const isUnassigned = keyboards.length > 0 && keyboards.every(keyboard => keyboard.input_device === null)
  const crescendo = listPlayed(enclosures)
  const divisions = listDivisions(stops, couplers, keyboards)
  const tremulantsOf = ({ name, added }: Division) => (added ? [] : tremulants.filter(({ keyboard }) => keyboard === name))
  const otherTremulants = tremulants.filter(tremulant => !divisions.some(division => tremulantsOf(division).includes(tremulant)))
  const learn = (is_enable: boolean) =>
    selected && void startLearning({ target: 'stop', stop_index: selected.stop.index, channel: selected.channel, is_enable })

  return (
    <div className="flex flex-col gap-4">
      {channel === null && isUnassigned && (
        <p className="rounded-lg border bg-card p-3 text-sm text-muted-foreground">
          {t('stops_assign_hint', { tab: t('keyboards_title') })}
        </p>
      )}
      {divisions.map(division => {
        const { name, stops: group, couplers: divisionCouplers, added } = division
        const divisionTremulants = tremulantsOf(division)
        return (
          <section key={added ? `added ${added.channel}` : name} className={CARD}>
            <h3 className={CARD_TITLE}>{name}</h3>
            <div className="flex flex-col gap-4">
              {(added ? [group] : listColumns(group)).map(column => (
                <div key={column[0]?.index} className="grid grid-cols-2 gap-1.5 sm:grid-cols-[repeat(auto-fill,minmax(170px,1fr))]">
                  {column.map(stop => {
                    const played = added?.channel ?? channel
                    const active = played === null ? isStopOn(stop, keyboards) : stop.active_channels.includes(played)
                    return (
                      <Tile
                        key={stop.index}
                        active={active}
                        title={stop.name}
                        className={cn(
                          'flex flex-wrap items-center gap-x-2 rounded-md px-3 py-2.5 text-sm aria-[pressed=false]:bg-secondary',
                          [null, channel].some(own => crescendo.stops.has(stopKey(stop.index, added?.channel ?? own))) && PLAYED
                        )}
                        onTap={() => void setStop(stop, played, !active)}
                        onLongPress={() =>
                          setSelected({ stop, keyboard: added?.name ?? stop.keyboard ?? '', channel: played ?? stop.channel ?? 0 })
                        }>
                        <span className="max-w-full flex-auto truncate">{added ? stop.name : stopName(stop)}</span>
                      </Tile>
                    )
                  })}
                </div>
              ))}
            </div>
            {added && (
              <Button variant="ghost" size="sm" className="mt-1.5 text-muted-foreground" onClick={() => setChoosing(added)}>
                {group.length > 0 ? <PencilIcon /> : <PlusIcon />}
                {t('stops_choose')}
              </Button>
            )}
            {divisionCouplers.length + divisionTremulants.length > 0 && (
              <div className="mt-3 flex flex-wrap gap-1.5">
                {divisionCouplers.map(coupler => (
                  <LearnableButton
                    key={coupler.id}
                    button={{ kind: 'coupler', id: coupler.id }}
                    title={coupler.name}
                    isActive={coupler.active}
                    className={cn('px-4 py-2 text-sm', crescendo.couplers.has(coupler.id) && PLAYED)}
                    onPress={() => void setCoupler(coupler.id, !coupler.active)}>
                    {coupler.label}
                  </LearnableButton>
                ))}
                {divisionTremulants.map(tremulant => (
                  <TremulantTile key={tremulant.id} tremulant={tremulant} />
                ))}
              </div>
            )}
            {enclosures
              .filter(
                ({ channels }) =>
                  !added && group.some(stop => !stop.is_key_noise && stop.channel !== null && channels.includes(stop.channel))
              )
              .map(enclosure => (
                <SwellPedal key={enclosure.id} enclosure={enclosure} />
              ))}
          </section>
        )
      })}
      {otherTremulants.length > 0 && (
        <section className={CARD}>
          <h3 className={CARD_TITLE}>{t('tremulants_title')}</h3>
          <div className="flex flex-wrap gap-1.5">
            {otherTremulants.map(tremulant => (
              <TremulantTile key={tremulant.id} tremulant={tremulant} />
            ))}
          </div>
        </section>
      )}
      {enclosures
        .filter(({ channels }) => channels.length === 0)
        .map(enclosure => (
          <section key={enclosure.id} className={CARD}>
            <h3 className={CARD_TITLE}>{enclosure.label}</h3>
            {enclosure.crescendo ? (
              <CrescendoCard enclosure={enclosure} crescendo={enclosure.crescendo} />
            ) : (
              <SwellPedal enclosure={enclosure} isLabeled={false} />
            )}
          </section>
        ))}
      {selected && (
        <ActionDialog
          title={selected.stop.name}
          description={channel === null ? selected.keyboard : t('stop_actions_channel_fmt', { num: channel + 1 })}
          onClose={() => setSelected(undefined)}
          actions={[
            { label: t('stop_action_learn_enable'), onSelect: () => learn(true) },
            { label: t('stop_action_learn_disable'), onSelect: () => learn(false) },
            {
              label: t('stop_action_clear'),
              variant: 'destructive',
              onSelect: () =>
                void attempt(
                  () => api.clearStopBinding(selected.stop.index, selected.channel),
                  'err_clear_fmt',
                  channel === null
                    ? t('toast_cleared_tremulant_fmt', { name: selected.stop.name })
                    : t('toast_cleared_stop_fmt', { name: selected.stop.name, num: selected.channel + 1 })
                )
            }
          ]}
        />
      )}
      {choosing && <ChooseStopsDialog manual={choosing} onClose={() => setChoosing(undefined)} />}
    </div>
  )
}
