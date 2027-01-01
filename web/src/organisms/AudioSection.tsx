import { changeAudio } from '../lib/actions'
import { api } from '../lib/api'
import { t } from '../lib/i18n'
import { useAudio, useReverbs } from '../lib/queries'
import { Card } from '../molecules/Card'
import { SliderSetting } from '../molecules/SliderSetting'
import { MicrophonesCard } from './MicrophonesCard'
import { ReverbCard } from './ReverbCard'

export const AudioSection = () => {
  const { data: audio } = useAudio()
  const { data: reverbs } = useReverbs()
  if (!audio) return null

  return (
    <>
      <Card title={t('audio_master_gain')}>
        <SliderSetting
          label={t('audio_master_gain')}
          value={audio.gain}
          min={0}
          max={2}
          step={0.01}
          decimals={2}
          onCommit={gain => void changeAudio({ gain }, () => api.setGain(gain), 'err_gain_fmt')}
        />
      </Card>
      {audio.microphones.length > 0 && <MicrophonesCard microphones={audio.microphones} outputPairs={audio.output_pairs} />}
      <Card title={t('audio_polyphony')}>
        <SliderSetting
          label={t('audio_polyphony')}
          value={audio.polyphony}
          min={16}
          max={512}
          step={16}
          onCommit={polyphony => void changeAudio({ polyphony }, () => api.setPolyphony(polyphony), 'err_polyphony_fmt')}
        />
      </Card>
      {reverbs && <ReverbCard audio={audio} reverbs={reverbs} />}
    </>
  )
}
