import { PencilIcon } from 'lucide-react'
import { useState } from 'react'
import type { Combination } from '../lib/api'
import { formatNumber } from '../lib/format'
import { t } from '../lib/i18n'
import { ActionDialog } from './ActionDialog'
import { combinationActions, RenameCombinationDialog } from './RenameCombinationDialog'

export const CombinationName = ({ combination }: { combination: Combination }) => {
  const [dialog, setDialog] = useState<'actions' | 'name'>()
  const { number, name } = combination
  const close = () => setDialog(undefined)
  return (
    <>
      <button
        type="button"
        title={t('combination_name')}
        className="flex min-w-0 items-center gap-1.5 text-muted-foreground hover:text-foreground"
        onClick={() => setDialog('actions')}>
        <span className="truncate">{name || t('combination_name')}</span>
        <PencilIcon className="size-3 shrink-0" />
      </button>
      {dialog === 'actions' && (
        <ActionDialog
          title={`${formatNumber(number)} ${name}`}
          onClose={close}
          actions={combinationActions(number, () => setDialog('name'))}
        />
      )}
      {dialog === 'name' && <RenameCombinationDialog number={number} name={name} onClose={close} />}
    </>
  )
}
