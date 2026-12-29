import { useState } from 'react'
import { Button } from '../atoms/button'
import { attempt } from '../lib/actions'
import { api } from '../lib/api'
import { channelChoices } from '../lib/format'
import { t } from '../lib/i18n'
import { useCouplers, useEnclosures, useOrgan, useStops } from '../lib/queries'
import { SelectSetting } from '../molecules/SelectSetting'
import { AddOrganButton } from '../organisms/AddOrganButton'
import { AudioSection } from '../organisms/AudioSection'
import { KeyboardsSection } from '../organisms/KeyboardsSection'
import { OrgansSection } from '../organisms/OrgansSection'
import { PresetsSection } from '../organisms/PresetsSection'
import { RecordingSection } from '../organisms/RecordingSection'
import { StopsSection } from '../organisms/StopsSection'
import { TremulantsSection } from '../organisms/TremulantsSection'
import { type Section, Shell } from '../templates/Shell'

interface PlayPageProps {
  tab: string
  onTabChange: (tab: string) => void
}

export const PlayPage = ({ tab, onTabChange }: PlayPageProps) => {
  const { data: organ } = useOrgan()
  const { data: stops = [] } = useStops()
  const { data: couplers = [] } = useCouplers()
  const { data: enclosures = [] } = useEnclosures()
  const [chosenChannel, setChannel] = useState<number | null>(null)
  const hasOwnKeyboards = stops.some(stop => stop.channel !== null)
  const channel = hasOwnKeyboards ? chosenChannel : (chosenChannel ?? 0)
  const ownKeyboard = { value: null, label: t('stops_own_keyboard') }

  const sections: Section[] = [
    {
      id: 'presets',
      label: t('tab_presets'),
      hint: t('presets_hint'),
      content: <PresetsSection />
    },
    {
      id: 'stops',
      label: t(couplers.length > 0 ? 'tab_stops_couplers' : 'tab_stops'),
      hint: t(channel === null ? 'stops_own_keyboard_hint' : 'stops_channel_hint'),
      extra: (
        <SelectSetting
          label={t('stops_channel_label')}
          value={channel}
          choices={[...(hasOwnKeyboards ? [ownKeyboard] : []), ...channelChoices()]}
          onSelect={setChannel}
        />
      ),
      content: <StopsSection channel={channel} />
    },
    {
      id: 'tremulants',
      label: t('tab_tremulants'),
      hint: t('tremulants_hint'),
      content: <TremulantsSection />
    },
    {
      id: 'keyboards',
      label: t('keyboards_title'),
      hint: enclosures.length > 0 ? `${t('keyboards_hint')} ${t('pedal_hint')}` : t('keyboards_hint'),
      content: <KeyboardsSection />
    },
    { id: 'audio', label: t('tab_audio'), content: <AudioSection /> },
    { id: 'recording', label: t('tab_recording'), content: <RecordingSection /> },
    {
      id: 'organs',
      label: t('tab_organs'),
      hint: t('organs_hint'),
      extra: <AddOrganButton />,
      content: <OrgansSection />
    }
  ]

  return (
    <Shell
      title={organ?.name || 'Rusty Pipes'}
      tab={tab}
      onTabChange={onTabChange}
      sections={sections}
      actions={
        <Button
          variant="destructive"
          className="bg-destructive! font-bold tracking-wider"
          onClick={() => void attempt(api.panic, 'err_panic_fmt', t('toast_panic'))}>
          {t('topbar_panic')}
        </Button>
      }
    />
  )
}
