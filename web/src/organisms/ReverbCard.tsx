import { changeAudio } from '../lib/actions'
import { api, type AudioSettings, type Reverb } from '../lib/api'
import { t } from '../lib/i18n'
import { Card } from '../molecules/Card'
import { type Choice, SelectSetting } from '../molecules/SelectSetting'
import { SliderSetting } from '../molecules/SliderSetting'

export const ReverbCard = ({ audio, reverbs }: { audio: AudioSettings; reverbs: Reverb[] }) => {
  const choices: Choice<number | null>[] = [
    { value: null, label: t('reverb_disabled') },
    ...reverbs.map(({ index, name }) => ({ value: index, label: name }))
  ]
  return (
    <Card title={t('audio_reverb_heading')}>
      {reverbs.length === 0 ? (
        <p className="text-sm text-muted-foreground">
          {t('reverb_empty')} <code className="break-all text-foreground select-all">{audio.reverb_dir}</code>
        </p>
      ) : (
        <>
          <div className="mb-3 flex flex-wrap items-center gap-3">
            <span>{t('audio_ir_label')}</span>
            <SelectSetting
              label={t('audio_ir_label')}
              className="flex-1"
              value={audio.active_reverb_index}
              choices={choices}
              onSelect={index => void changeAudio({ active_reverb_index: index }, () => api.selectReverb(index ?? -1), 'err_reverb_fmt')}
            />
          </div>
          <div className="flex items-center gap-3">
            <span>{t('audio_mix_label')}</span>
            <div className="flex-1">
              <SliderSetting
                label={t('audio_mix_label')}
                value={audio.reverb_mix}
                min={0}
                max={1}
                step={0.01}
                decimals={2}
                onCommit={mix => void changeAudio({ reverb_mix: mix }, () => api.setReverbMix(mix), 'err_mix_fmt')}
              />
            </div>
          </div>
        </>
      )}
    </Card>
  )
}
