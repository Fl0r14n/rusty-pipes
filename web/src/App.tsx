import { useState } from 'react'
import { Toaster } from './atoms/sonner'
import { useConnection } from './lib/connection'
import { useTranslations } from './lib/queries'
import { useIsDark } from './lib/theme'
import { LearnDialog } from './organisms/LearnDialog'
import { LoadingDialog } from './organisms/LoadingDialog'
import { ConfigPage } from './pages/ConfigPage'
import { PlayPage } from './pages/PlayPage'

export const App = () => {
  const { mode } = useConnection()
  // Kept here, because the page is gone while another organ loads
  const [tab, setTab] = useState(() => location.hash.slice(1))
  const openTab = (id: string) => {
    setTab(id)
    // Survives a reload, without filling the history
    history.replaceState(null, '', `#${id}`)
  }
  // Rendering here again updates the texts of the whole page
  const { data: translations } = useTranslations()
  const isDark = useIsDark()
  // The texts come from the server, so there is only the name until then
  if (!translations) return <p className="animate-pulse p-8 text-center text-muted-foreground">Rusty Pipes</p>

  return (
    <>
      {mode === 'play' && <PlayPage tab={tab} onTabChange={openTab} />}
      {mode === 'config' && <ConfigPage />}
      <LearnDialog />
      <LoadingDialog />
      <Toaster theme={isDark ? 'dark' : 'light'} position="top-center" offset={64} mobileOffset={104} />
    </>
  )
}
