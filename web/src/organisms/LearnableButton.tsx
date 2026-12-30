import { type ReactNode, useState } from 'react'
import { Tile } from '../atoms/Tile'
import { attempt } from '../lib/actions'
import { api, type ConsoleButton } from '../lib/api'
import { startLearning } from '../lib/connection'
import { t } from '../lib/i18n'
import { type Action, ActionDialog } from './ActionDialog'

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
        <ActionDialog
          title={title}
          onClose={() => setIsOpen(false)}
          actions={[
            { label: t('preset_action_learn'), onSelect: () => void startLearning({ target: 'button', button }) },
            { label: t('preset_action_clear'), onSelect: () => void attempt(() => api.clearButtonBinding(button), 'err_clear_fmt') },
            ...moreActions
          ]}
        />
      )}
    </>
  )
}
