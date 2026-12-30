import { SaveIcon } from 'lucide-react'
import { pressButton } from '../lib/combinations'
import { t } from '../lib/i18n'
import { useCombinations } from '../lib/queries'
import { LearnableButton } from './LearnableButton'

export const SetButton = () => {
  const { data: saved } = useCombinations()
  return (
    <LearnableButton
      button={{ kind: 'set' }}
      title={t('combination_set')}
      isActive={saved?.is_setting ?? false}
      className="flex shrink-0 items-center gap-1.5 self-start px-3 py-2 text-sm aria-pressed:border-destructive aria-pressed:bg-destructive aria-pressed:text-white"
      onPress={() => pressButton({ kind: 'set' })}>
      <SaveIcon className="size-4" />
      {t('combination_set')}
    </LearnableButton>
  )
}
