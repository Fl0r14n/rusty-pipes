import { VolumeXIcon } from 'lucide-react'
import { useState } from 'react'
import { Button } from '../atoms/button'
import { attempt } from '../lib/actions'
import { api } from '../lib/api'
import { channelChoices } from '../lib/format'
import { t } from '../lib/i18n'
import { useAudio, useCombinations, useConcerts, useCouplers, useMidiFile, useOrgan, useStops } from '../lib/queries'
import { SelectSetting } from '../molecules/SelectSetting'
import { AddOrganButton } from '../organisms/AddOrganButton'
import { AudioSection } from '../organisms/AudioSection'
import { CombinationPanel } from '../organisms/CombinationPanel'
import { ConcertLine } from '../organisms/ConcertLine'
import { ConcertSection } from '../organisms/ConcertSection'
import { KeyboardsSection } from '../organisms/KeyboardsSection'
import { MidiFileSection } from '../organisms/MidiFileSection'
import { OrgansSection } from '../organisms/OrgansSection'
import { PlayerBar } from '../organisms/PlayerBar'
import { RecordingBar } from '../organisms/RecordingBar'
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
  const { data: file } = useMidiFile()
  const { data: audio } = useAudio()
  const { data: combinations } = useCombinations()
  const { data: concerts } = useConcerts()
  const recordingSince = audio?.recording_since ?? null
  const [chosenChannel, setChannel] = useState(0)
  const hasOwnKeyboards = stops.some(stop => stop.channel !== null)
  const channel = hasOwnKeyboards ? null : chosenChannel

  const sections: Section[] = [
    {
      id: 'stops',
      label: t(couplers.length > 0 ? 'tab_stops_couplers' : 'tab_stops'),
      hint: t('stops_channel_hint'),
      hasOwnTitle: channel === null,
      extra: channel !== null && (
        <SelectSetting label={t('stops_channel_label')} value={channel} choices={channelChoices()} onSelect={setChannel} />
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
      hasOwnTitle: true,
      content: <KeyboardsSection />
    },
    ...(concerts ? [{ id: 'concert', label: t('tab_concert'), hasOwnTitle: true, content: <ConcertSection all={concerts} /> }] : []),
    { id: 'audio', label: t('tab_audio'), content: <AudioSection /> },
    {
      id: 'recording',
      label: t('tab_recording'),
      content: (
        <>
          <MidiFileSection />
          <RecordingSection />
        </>
      )
    },
    {
      id: 'organs',
      label: t('tab_organs'),
      hint: t('organs_hint'),
      extra: <AddOrganButton />,
      content: <OrgansSection />
    }
  ]

  const shownTab = sections.some(({ id }) => id === tab) ? tab : 'stops'
  const hasPanel = combinations !== undefined && ['stops', 'keyboards', ...(concerts?.place ? ['concert'] : [])].includes(shownTab)

  return (
    <Shell
      title={organ?.name || 'Rusty Pipes'}
      tab={shownTab}
      onTabChange={onTabChange}
      sections={sections}
      actions={
        <Button
          variant="outline"
          size="icon"
          title={t('topbar_panic')}
          aria-label={t('topbar_panic')}
          className="hover:bg-destructive! hover:text-white focus-visible:bg-destructive! active:bg-destructive!"
          onClick={() => void attempt(api.panic, 'err_panic_fmt', t('toast_panic'))}>
          <VolumeXIcon />
        </Button>
      }
      panel={
        hasPanel && (
          <>
            {shownTab !== 'concert' && <ConcertLine onSelect={() => onTabChange('concert')} />}
            <CombinationPanel saved={combinations} />
          </>
        )
      }
      footer={
        (file || recordingSince !== null) && (
          <div className="flex flex-col gap-2">
            {audio && recordingSince !== null && <RecordingBar audio={audio} since={recordingSince} />}
            {file && <PlayerBar file={file} />}
          </div>
        )
      }
    />
  )
}
