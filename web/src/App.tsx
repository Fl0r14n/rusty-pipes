import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'
import { Toaster } from './atoms/sonner'
import { api } from './lib/api'
import { useConnection } from './lib/connection'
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
  const { data: translations } = useQuery({
    queryKey: ['translations'],
    queryFn: api.translations,
    enabled: false
  })
  // The texts come from the server, so there is only the name until then
  if (!translations) return <p className="animate-pulse p-8 text-center text-muted-foreground">Rusty Pipes</p>

  return (
    <>
      {mode === 'play' && <PlayPage tab={tab} onTabChange={openTab} />}
      {mode === 'config' && <ConfigPage translations={translations} />}
      <LearnDialog />
      <LoadingDialog />
      <Toaster position="top-center" offset={64} mobileOffset={104} />
    </>
  )
}
