import { type ReactNode, useState } from 'react'
import { Tile } from '../atoms/Tile'
import type { ConsoleButton } from '../lib/api'
import type { Action } from './ActionDialog'
import { ControlDialog } from './ControlDialog'

interface LearnableButtonProps {
  button: ConsoleButton
  title: string
  isActive?: boolean
  className?: string
  moreActions?: Action[]
  onPress: () => void
  children: ReactNode
}

export const LearnableButton = ({
  button,
  title,
  isActive = false,
  className = '',
  moreActions = [],
  onPress,
  children
}: LearnableButtonProps) => {
  const [isOpen, setIsOpen] = useState(false)
  return (
    <>
      <Tile active={isActive} title={title} className={className} onTap={onPress} onLongPress={() => setIsOpen(true)}>
        {children}
      </Tile>
      {isOpen && (
        <ControlDialog control={{ kind: 'button', button }} title={title} moreActions={moreActions} onClose={() => setIsOpen(false)} />
      )}
    </>
  )
}
