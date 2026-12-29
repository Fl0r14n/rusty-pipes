import { useState } from 'react'
import { Button } from '../atoms/button'
import { Tile } from '../atoms/Tile'
import { attempt } from '../lib/actions'
import { api, type Coupler, type Stop } from '../lib/api'
import { sendCommand, startLearning } from '../lib/connection'
import { describeOtherChannels, isStopOn, listDivisions, stopName } from '../lib/format'
import { t } from '../lib/i18n'
import { patch, refresh, useCouplers, useEnclosures, useKeyboards, useStops } from '../lib/queries'
import { ActionDialog } from './ActionDialog'
import { SwellPedal } from './SwellPedal'

const setStop = async (stop: Stop, channel: number | null, active: boolean) => {
  const { index } = stop
  const switched = channel ?? stop.channel ?? 0
  const others = stop.active_channels.filter(other => other !== switched)
  const isOffEverywhere = channel === null && !active
  const channels = isOffEverywhere ? [] : active ? [...others, switched].sort((a, b) => a - b) : others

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

interface StopsSectionProps {
  /** Without a channel, each stop is switched for its own keyboard */
  channel: number | null
}

export const StopsSection = ({ channel }: StopsSectionProps) => {
  const { data: stops = [] } = useStops()
  const { data: couplers = [] } = useCouplers()
  const { data: enclosures = [] } = useEnclosures()
  const { data: keyboards = [] } = useKeyboards()
  const [selected, setSelected] = useState<Stop>()
  const isUnassigned = keyboards.length > 0 && keyboards.every(keyboard => keyboard.input_device === null)
  const learnChannel = channel ?? selected?.channel ?? 0
  const learn = (stop: Stop, is_enable: boolean) =>
    startLearning({ target: 'stop', stop_index: stop.index, channel: learnChannel, is_enable })

  return (
    <div className="flex flex-col gap-4">
      {channel === null && isUnassigned && (
        <p className="rounded-lg border bg-card p-3 text-sm text-muted-foreground">
          {t('stops_assign_hint', { tab: t('keyboards_title') })}
        </p>
      )}
      {listDivisions(stops, couplers).map(({ name: division, stops: group, couplers: divisionCouplers }) => (
        <section key={division} className="rounded-lg border border-l-4 border-l-primary bg-card p-3.5">
          <h3 className="mb-3 border-b pb-2 font-bold tracking-wide text-primary">{division}</h3>
          <div className="grid grid-cols-2 gap-1.5 sm:grid-cols-[repeat(auto-fill,minmax(170px,1fr))]">
            {group.map(stop => {
              const active = channel === null ? isStopOn(stop) : stop.active_channels.includes(channel)
              const otherChannels = channel === null ? describeOtherChannels(stop) : ''
              return (
                <Tile
                  key={stop.index}
                  active={active}
                  title={stop.name}
                  className="flex flex-wrap items-center gap-x-2 rounded-md px-3 py-2.5 text-sm aria-[pressed=false]:bg-secondary"
                  onTap={() => void setStop(stop, channel, !active)}
                  onLongPress={() => setSelected(stop)}>
                  <span className="max-w-full flex-auto truncate">{stopName(stop)}</span>
                  {otherChannels && <span className="text-xs opacity-70">{t('channel_fmt', { num: otherChannels })}</span>}
                </Tile>
              )
            })}
          </div>
          {divisionCouplers.length > 0 && (
            <div className="mt-3 flex flex-wrap gap-1.5">
              {divisionCouplers.map(coupler => (
                <Button
                  key={coupler.id}
                  variant={coupler.active ? 'default' : 'outline'}
                  aria-pressed={coupler.active}
                  title={coupler.name}
                  onClick={() => void setCoupler(coupler.id, !coupler.active)}>
                  {coupler.label}
                </Button>
              ))}
            </div>
          )}
          {enclosures
            .filter(({ channels }) => group.some(stop => !stop.is_key_noise && stop.channel !== null && channels.includes(stop.channel)))
            .map(enclosure => (
              <SwellPedal key={enclosure.id} enclosure={enclosure} />
            ))}
        </section>
      ))}
      {enclosures
        .filter(({ channels }) => channels.length === 0)
        .map(enclosure => (
          <SwellPedal key={enclosure.id} enclosure={enclosure} />
        ))}
      {selected && (
        <ActionDialog
          title={selected.name}
          description={t('stop_actions_channel_fmt', { num: learnChannel + 1 })}
          onClose={() => setSelected(undefined)}
          actions={[
            { label: t('stop_action_learn_enable'), onSelect: () => void learn(selected, true) },
            { label: t('stop_action_learn_disable'), onSelect: () => void learn(selected, false) },
            {
              label: t('stop_action_clear'),
              variant: 'destructive',
              onSelect: () =>
                void attempt(
                  () => api.clearStopBinding(selected.index, learnChannel),
                  'err_clear_fmt',
                  t('toast_cleared_stop_fmt', { name: selected.name, num: learnChannel + 1 })
                )
            }
          ]}
        />
      )}
    </div>
  )
}
