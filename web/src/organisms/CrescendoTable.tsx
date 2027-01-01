import { cn } from 'cn'
import { RotateCcwIcon, SaveIcon, WandSparklesIcon } from 'lucide-react'
import { useState } from 'react'
import { Button } from '../atoms/button'
import { attempt } from '../lib/actions'
import { api, type Crescendo, type Enclosure, type Stop } from '../lib/api'
import { findStep, stopKey, toPosition } from '../lib/crescendo'
import { listColumns, listDivisions, stopName } from '../lib/format'
import { t } from '../lib/i18n'
import { usePedal } from '../lib/pedal'
import { useCouplers, useKeyboards, useStops } from '../lib/queries'
import { SelectSetting } from '../molecules/SelectSetting'
import { ConfirmDialog } from './ConfirmDialog'

interface CrescendoTableProps {
  enclosure: Enclosure
  crescendo: Crescendo
}

interface Row {
  key: string
  /** Of a group, which gets some space above */
  isFirst: boolean
  name: string
  steps: number[]
  target: { stop: number; channel?: number } | { coupler: string }
}

const COUNTS = Array.from({ length: 60 }, (_, i) => ({ value: i + 1, label: String(i + 1) }))
const NAME = 'sticky left-0 z-10 max-w-28 min-w-28 truncate sm:max-w-44 bg-card pr-3 text-left font-normal'

/** The steps are the columns, the stops and couplers the rows */
export const CrescendoTable = ({ enclosure, crescendo }: CrescendoTableProps) => {
  const { data: stops = [] } = useStops()
  const { data: couplers = [] } = useCouplers()
  const { data: keyboards = [] } = useKeyboards()
  const { shown, move } = usePedal(enclosure)
  const { id } = enclosure
  const current = findStep(crescendo, shown)
  const [asking, setAsking] = useState<'fill' | 'reset'>()
  const [isFilling, setIsFilling] = useState(false)
  const isEmpty = crescendo.stops.length === 0 && crescendo.couplers.length === 0
  const numbers = COUNTS.slice(0, crescendo.step_count).map(({ value }) => value)

  const fill = async () => {
    setIsFilling(true)
    await attempt(() => api.fillSteps(id), 'err_save_fmt')
    setIsFilling(false)
  }
  const reset = () => void attempt(() => api.resetSteps(id), 'err_save_fmt')

  const stepsOf = new Map(crescendo.stops.map(({ index, channel, steps }) => [stopKey(index, channel), steps]))
  const toRow = (stop: Stop, name: string, channel: number | null): Row => ({
    key: stopKey(stop.index, channel),
    name,
    isFirst: false,
    steps: stepsOf.get(stopKey(stop.index, channel)) ?? [],
    target: { stop: stop.index, ...(channel !== null && { channel }) }
  })
  const divisions = listDivisions(
    stops.filter(({ is_key_noise }) => !is_key_noise),
    couplers,
    keyboards
  ).map(({ name, added, stops: group, couplers: groupCouplers }) => ({
    key: added ? `added ${added.channel}` : name,
    name,
    rows: [
      ...(added ? [group] : listColumns(group)).flatMap((column, i) =>
        column.map((stop, j) => ({
          ...toRow(stop, added ? stop.name : stopName(stop), added?.channel ?? null),
          isFirst: i > 0 && j === 0
        }))
      ),
      ...groupCouplers.map((coupler, i): Row => ({
        key: `coupler ${coupler.id}`,
        name: coupler.label,
        isFirst: i === 0,
        steps: crescendo.couplers.find(other => other.id === coupler.id)?.steps ?? [],
        target: { coupler: coupler.id }
      }))
    ]
  }))
  // Without keyboards in the organ definition, stops are taken for the channel that they were on for
  const channels = keyboards.length > 0 ? [] : new Set(crescendo.stops.flatMap(({ channel }) => channel ?? []))
  const taken = [...channels]
    .toSorted((a, b) => a - b)
    .map(channel => ({
      key: `channel ${channel}`,
      name: t('channel_fmt', { num: channel + 1 }),
      rows: stops.filter(({ index }) => stepsOf.has(stopKey(index, channel))).map(stop => toRow(stop, stop.name, channel))
    }))

  return (
    <div className="flex min-h-0 flex-col gap-3">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
        <span className="flex items-center gap-2 text-sm text-muted-foreground">
          {t('steps_count')}
          <SelectSetting
            label={t('steps_count')}
            value={crescendo.step_count}
            choices={COUNTS}
            onSelect={step_count => void attempt(() => api.changePedal(id, { step_count }), 'err_save_fmt')}
          />
        </span>
        <Button variant="outline" disabled={current === 0} onClick={() => void attempt(() => api.takeStep(id, current), 'err_save_fmt')}>
          <SaveIcon />
          {t('step_take')}
          {current > 0 && ` → ${current}`}
        </Button>
        <Button variant="outline" disabled={isFilling} onClick={() => (isEmpty ? void fill() : setAsking('fill'))}>
          <WandSparklesIcon className={cn(isFilling && 'animate-pulse')} />
          {t('steps_fill')}
        </Button>
        {crescendo.is_default !== null && (
          <Button variant="outline" disabled={crescendo.is_default} onClick={() => (isEmpty ? reset() : setAsking('reset'))}>
            <RotateCcwIcon />
            {t('steps_reset')}
          </Button>
        )}
        <p className="basis-full text-sm text-muted-foreground">{t('steps_hint')}</p>
      </div>
      <div className="max-h-[70dvh] min-h-0 overflow-auto">
        <table data-crescendo className="border-separate border-spacing-px text-sm">
          <thead>
            <tr>
              <th className={cn(NAME, 'top-0 z-20 text-muted-foreground')}>{t('steps_count')}</th>
              {numbers.map(step => (
                <th key={step} className="sticky top-0 z-10 bg-card p-0">
                  <button
                    type="button"
                    aria-pressed={step === current}
                    className={cn(
                      'h-8 w-9 rounded-sm font-semibold text-muted-foreground tabular-nums hover:bg-secondary',
                      step === current && 'bg-foreground! text-background'
                    )}
                    onClick={() => move(step === current ? 0 : toPosition(crescendo, step))}>
                    {step}
                  </button>
                </th>
              ))}
            </tr>
          </thead>
          {[...divisions, ...taken]
            .filter(({ rows }) => rows.length > 0)
            .map(({ key: divisionKey, name: division, rows }) => (
              <tbody key={divisionKey}>
                <tr>
                  <th className={cn(NAME, 'pt-3 pb-1 font-bold text-primary')}>{division}</th>
                </tr>
                {rows.map(({ key, name, steps, target, isFirst }) => (
                  <tr key={key} className={cn(isFirst && '*:pt-3')}>
                    <th title={name} className={NAME}>
                      {name}
                    </th>
                    {numbers.map(step => {
                      const active = steps.includes(step)
                      return (
                        <td key={step} className="p-0">
                          <button
                            type="button"
                            aria-label={`${name}, ${step}`}
                            aria-pressed={active}
                            className={cn(
                              'block h-7 w-9 rounded-sm bg-secondary outline-none hover:bg-input focus-visible:ring-2 focus-visible:ring-ring',
                              step === current && 'bg-input',
                              active && 'bg-primary/75 hover:bg-primary/60',
                              active && step === current && 'bg-primary'
                            )}
                            onClick={() => void attempt(() => api.changeStep(id, step, { ...target, active: !active }), 'err_save_fmt')}
                          />
                        </td>
                      )
                    })}
                  </tr>
                ))}
              </tbody>
            ))}
        </table>
      </div>
      {asking && (
        <ConfirmDialog
          question={t(`steps_${asking}_ask`)}
          details={t(`steps_${asking}_hint`)}
          confirmLabel={t(`steps_${asking}`)}
          onConfirm={() => (asking === 'fill' ? void fill() : reset())}
          onClose={() => setAsking(undefined)}
        />
      )}
    </div>
  )
}
