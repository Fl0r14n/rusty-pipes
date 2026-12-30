import { attempt } from '../lib/actions'
import { api, type Preset } from '../lib/api'
import { t } from '../lib/i18n'
import { NameDialog } from './NameDialog'

export const SavePresetDialog = ({ preset, onClose }: { preset: Preset; onClose: () => void }) => (
  <NameDialog
    title={t('modal_save_preset_title')}
    description={`${t('modal_save_preset_slot_label')} F${preset.slot}`}
    name={preset.name ?? ''}
    placeholder={t('modal_save_preset_placeholder')}
    onSave={name => attempt(() => api.savePreset(preset.slot, name), 'err_save_fmt', t('toast_saved_fmt', { name }))}
    onClose={onClose}
  />
)
