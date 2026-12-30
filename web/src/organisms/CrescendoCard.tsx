import { ChevronDownIcon, ChevronUpIcon } from 'lucide-react'
import { useState } from 'react'
import { Button } from '../atoms/button'
import type { Crescendo, Enclosure } from '../lib/api'
import { t } from '../lib/i18n'
import { CrescendoTable } from './CrescendoTable'
import { SwellPedal } from './SwellPedal'

interface CrescendoCardProps {
  enclosure: Enclosure
  crescendo: Crescendo
}

/** On the page with the stops, so that they can be drawn and taken into a step */
export const CrescendoCard = ({ enclosure, crescendo }: CrescendoCardProps) => {
  const [isOpen, setIsOpen] = useState(crescendo.stops.length + crescendo.couplers.length === 0)
  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-x-4">
        <div className="min-w-60 flex-1">
          <SwellPedal enclosure={enclosure} isLabeled={false} />
        </div>
        <Button variant="ghost" size="sm" aria-expanded={isOpen} className="mt-3 text-muted-foreground" onClick={() => setIsOpen(!isOpen)}>
          {t('steps_edit')}
          {isOpen ? <ChevronUpIcon /> : <ChevronDownIcon />}
        </Button>
      </div>
      {isOpen && <CrescendoTable enclosure={enclosure} crescendo={crescendo} />}
    </div>
  )
}
