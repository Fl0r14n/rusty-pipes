import { cn } from 'cn'
import { useState } from 'react'
import type { ConsoleButton } from '../lib/api'
import { pressButton } from '../lib/combinations'
import { LearnableButton } from './LearnableButton'
import { combinationActions, RenameCombinationDialog } from './RenameCombinationDialog'

interface CombinationTileProps {
  button: ConsoleButton
  label: string
  name?: string | undefined
  /** The number of the combination that can be renamed and deleted here */
  savedNumber?: number | undefined
  isSaved: boolean
  isActive: boolean
  /** Called, but not as saved any more */
  isChanged: boolean
}

export const CombinationTile = ({ button, label, name, savedNumber, isSaved, isActive, isChanged }: CombinationTileProps) => {
  const [isRenaming, setIsRenaming] = useState(false)
  if (savedNumber === undefined && isRenaming) setIsRenaming(false)
  return (
    <>
      <LearnableButton
        button={button}
        title={name ? `${label} ${name}` : label}
        isActive={isActive && !isChanged}
        className={cn(
          'max-w-32 min-w-11 px-2 py-2 text-center text-sm',
          !isSaved && 'border-dashed',
          isActive && isChanged && 'border-primary text-primary'
        )}
        onPress={() => pressButton(button)}
        moreActions={savedNumber === undefined ? [] : combinationActions(savedNumber, () => setIsRenaming(true))}>
        <span className={cn('block font-semibold tabular-nums', !isSaved && 'opacity-60')}>{label}</span>
        {name && <span className="block truncate text-xs">{name}</span>}
      </LearnableButton>
      {isRenaming && savedNumber !== undefined && (
        <RenameCombinationDialog number={savedNumber} name={name ?? ''} onClose={() => setIsRenaming(false)} />
      )}
    </>
  )
}
