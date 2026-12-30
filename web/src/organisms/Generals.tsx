import { attempt } from '../lib/actions'
import { api } from '../lib/api'
import { t } from '../lib/i18n'
import { SHARED_COLOR } from '../lib/keys'
import { useCombinations } from '../lib/queries'
import { ColorMark } from '../molecules/ColorMark'
import { ButtonRow } from './ButtonRow'
import { CombinationTile } from './CombinationTile'

export const Generals = () => {
  const { data: saved } = useCombinations()
  if (!saved) return null
  const { combinations, current, is_changed, generals } = saved
  return (
    <section data-generals className="rounded-lg border bg-card">
      <ButtonRow
        title={t('generals')}
        heading={
          <span className="flex gap-3">
            <ColorMark colors={[SHARED_COLOR]} />
            <h3 className="font-semibold">{t('generals')}</h3>
          </span>
        }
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
