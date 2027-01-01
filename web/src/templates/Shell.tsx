import type { ReactNode } from 'react'
import { StatusDot } from '../atoms/StatusDot'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '../atoms/tabs'
import { useIsWide } from '../lib/media'
import { Preferences } from '../organisms/Preferences'

export interface Section {
  id: string
  label: string
  hint?: string
  /** The content names itself */
  hasOwnTitle?: boolean
  extra?: ReactNode
  content: ReactNode
}

interface ShellProps {
  title: string
  tab: string
  onTabChange: (tab: string) => void
  sections: Section[]
  actions?: ReactNode
  /** On the right, or at the bottom of narrow screens */
  panel?: ReactNode
  footer?: ReactNode
}

export const Shell = ({ title, tab, onTabChange, sections, actions, panel, footer }: ShellProps) => {
  const isWide = useIsWide()
  return (
    <Tabs value={tab} onValueChange={onTabChange} className="min-h-dvh gap-0">
      <header className="sticky top-0 z-40 grid grid-cols-[1fr_auto] items-center gap-2 border-b bg-card px-3 pt-[max(0.5rem,env(safe-area-inset-top))] pb-2 lg:grid-cols-[1fr_auto_1fr] lg:px-4">
        <div className="flex min-w-0 items-center gap-2.5">
          <StatusDot />
          <h1 className="truncate font-semibold">{title}</h1>
        </div>
        <div className="flex justify-end gap-2 lg:order-last">
          <Preferences />
          {actions}
        </div>
        <TabsList variant="line" className="col-span-2 w-full justify-start overflow-x-auto [scrollbar-width:none] lg:col-span-1 lg:w-fit">
          {sections.map(({ id, label }) => (
            <TabsTrigger
              key={id}
              value={id}
              className="flex-none px-3 after:hidden data-[state=active]:bg-secondary! data-[state=active]:text-primary!">
              {label}
            </TabsTrigger>
          ))}
        </TabsList>
      </header>
      <div className="mx-auto flex w-full max-w-7xl flex-1 items-start gap-4 p-3 pb-[calc(1.5rem+env(safe-area-inset-bottom))] lg:p-4">
        <main className="min-w-0 flex-1">
          {sections.map(({ id, label, hint, hasOwnTitle, extra, content }) => (
            <TabsContent key={id} value={id}>
              {!hasOwnTitle && (
                <div className="mt-1 mb-4 flex flex-wrap items-center justify-between gap-x-6 gap-y-2">
                  <div>
                    <h2 className="text-lg font-semibold">{label}</h2>
                    {hint && <p className="text-sm text-muted-foreground">{hint}</p>}
                  </div>
                  {extra}
                </div>
              )}
              {content}
            </TabsContent>
          ))}
        </main>
        {isWide && panel && <aside className="sticky top-17 w-64 shrink-0 rounded-xl border bg-card p-3">{panel}</aside>}
      </div>
      {(footer || (!isWide && panel)) && (
        <footer className="sticky bottom-0 z-40 flex flex-col gap-2 border-t bg-card px-3 pt-2 pb-[max(0.5rem,env(safe-area-inset-bottom))] lg:px-4">
          {!isWide && panel}
          {footer}
        </footer>
      )}
    </Tabs>
  )
}
