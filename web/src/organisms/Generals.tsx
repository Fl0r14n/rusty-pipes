import { attempt } from '../lib/actions'
import { api } from '../lib/api'
import { t } from '../lib/i18n'
import { useCombinations } from '../lib/queries'
import { ButtonRow } from './ButtonRow'
import { CombinationTile } from './CombinationTile'

export const Generals = () => {
  const { data: saved } = useCombinations()
  if (!saved) return null
  const { combinations, current, is_changed, generals } = saved
  return (
    <section data-generals className="rounded-lg border bg-card px-4 py-3 text-center">
      {generals.length > 0 && <h3 className="mb-3 text-left font-semibold">{t('generals')}</h3>}
      <ButtonRow
        title={t('generals')}
        addLabel={t('generals_add')}
        count={generals.length}
        onCount={count => attempt(() => api.setGeneralCount(count), 'err_update_fmt')}
        toTile={number => {
          const combination = combinations.find(other => other.number === number)
          return (
            <CombinationTile
              key={number}
              button={{ kind: 'number', number }}
              label={generals[number - 1] ?? String(number)}
              name={combination?.name}
              savedNumber={combination?.number}
              isSaved={combination !== undefined}
              isActive={current === number}
              isChanged={is_changed}
            />
          )
        }}
      />
    </section>
  )
}
