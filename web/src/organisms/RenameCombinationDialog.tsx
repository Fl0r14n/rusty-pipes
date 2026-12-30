import { attempt } from '../lib/actions'
import { api } from '../lib/api'
import { formatNumber } from '../lib/format'
import { t } from '../lib/i18n'
import type { Action } from './ActionDialog'
import { NameDialog } from './NameDialog'

export const combinationActions = (number: number, onRename: () => void): Action[] => [
  { label: t('recording_rename'), onSelect: onRename },
  {
    label: t('combination_delete'),
    variant: 'destructive',
    onSelect: () => void attempt(() => api.deleteCombination(number), 'err_update_fmt')
  }
]

interface RenameCombinationDialogProps {
  number: number
  name: string
  onClose: () => void
}

export const RenameCombinationDialog = ({ number, name, onClose }: RenameCombinationDialogProps) => (
  <NameDialog
    title={t('combination_name')}
    description={formatNumber(number)}
    name={name}
    placeholder={t('combination_name')}
    canBeEmpty
    onSave={typed => attempt(() => api.renameCombination(number, typed), 'err_save_fmt')}
    onClose={onClose}
  />
)
