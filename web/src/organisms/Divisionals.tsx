import { attempt } from '../lib/actions'
import { api } from '../lib/api'
import { t } from '../lib/i18n'
import { useCombinations } from '../lib/queries'
import { ButtonRow } from './ButtonRow'
import { CombinationTile } from './CombinationTile'

interface DivisionalsProps {
  channel: number
  keyboardName: string
}

export const Divisionals = ({ channel, keyboardName }: DivisionalsProps) => {
  const { data: saved } = useCombinations()
  const divisionals = saved?.divisionals.find(other => other.channel === channel)
  if (!divisionals) return null
  const { keyboard, count, current } = divisionals
  return (
    <div data-divisionals>
      <ButtonRow
        title={`${t('divisionals')}: ${keyboardName}`}
        addLabel={t('divisionals_add')}
        count={count}
        onCount={typed => attempt(() => api.setDivisionalCount(keyboard, typed), 'err_update_fmt')}
        toTile={number => (
          <CombinationTile
            key={number}
            button={{ kind: 'divisional', keyboard, number }}
            label={String(number)}
            isSaved={divisionals.saved.includes(number)}
            isActive={current === number}
            isChanged={divisionals.is_changed}
          />
        )}
      />
    </div>
  )
}
