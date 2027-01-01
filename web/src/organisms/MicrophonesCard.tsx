import { RotateCcwIcon, Volume2Icon } from 'lucide-react'
import { Button } from '../atoms/button'
import { attempt, changeAudio } from '../lib/actions'
import { api, type Microphone } from '../lib/api'
import { t } from '../lib/i18n'
import { Card } from '../molecules/Card'
import { SelectSetting } from '../molecules/SelectSetting'
import { SliderSetting } from '../molecules/SliderSetting'

const toPercent = (level: number) => Math.round(level / 1.27)
const toLevel = (percent: number) => Math.round(percent * 1.27)

interface MicrophonesCardProps {
  microphones: Microphone[]
  outputPairs: string[]
}

export const MicrophonesCard = ({ microphones, outputPairs }: MicrophonesCardProps) => {
  const isDefault = microphones.every(({ level, default_level }) => level === default_level)

  const change = (id: string, part: { level: number } | { pair: number }) =>
    void changeAudio(
      { microphones: microphones.map(microphone => (microphone.id === id ? { ...microphone, ...part } : microphone)) },
      () => api.changeMicrophone(id, part),
      'err_gain_fmt'
    )
  const reset = () =>
    void changeAudio(
      { microphones: microphones.map(microphone => ({ ...microphone, level: microphone.default_level })) },
      api.resetMicrophones,
      'err_gain_fmt'
    )

  return (
    <Card title={t('audio_microphones')}>
      <div className="grid gap-3">
        {microphones.map(({ id, name, level, pair }) => (
          <div key={id} className="flex flex-wrap items-center gap-3">
            <span className="min-w-20">{name}</span>
            <div className="min-w-40 flex-1">
              <SliderSetting
                label={name}
                value={toPercent(level)}
                min={0}
                max={100}
                step={1}
                unit="%"
                onCommit={percent => change(id, { level: toLevel(percent) })}
              />
            </div>
            {outputPairs.length > 1 && (
              <div className="flex gap-2">
                <SelectSetting
                  label={`${name}: ${t('config_outputs_heading')}`}
                  value={pair}
                  choices={outputPairs.map((label, value) => ({ value, label }))}
                  onSelect={other => change(id, { pair: other })}
                />
                <Button
                  variant="outline"
                  aria-label={`${name}: ${t('outputs_test')}`}
                  onClick={() => void attempt(() => api.testOutputs(pair), 'err_audio_device_fmt')}>
                  <Volume2Icon />
                  {t('outputs_test')}
                </Button>
              </div>
            )}
          </div>
        ))}
        <Button variant="outline" className="justify-self-start" disabled={isDefault} onClick={reset}>
          <RotateCcwIcon />
          {t('microphones_reset')}
        </Button>
      </div>
    </Card>
  )
}
