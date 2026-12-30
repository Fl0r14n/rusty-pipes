import { cn } from 'cn'
import { ChevronLeftIcon, ChevronRightIcon, EraserIcon, type LucideIcon, SaveIcon } from 'lucide-react'
import { useState } from 'react'
import type { Combinations, ConsoleButton } from '../lib/api'
import { pressButton, useCombinationKeys } from '../lib/combinations'
import { formatNumber } from '../lib/format'
import { t } from '../lib/i18n'
import { NumberDisplay } from '../molecules/NumberDisplay'
import { CombinationName } from './CombinationName'
import { LearnableButton } from './LearnableButton'

const KEY = 'relative flex h-12 flex-col items-center justify-center p-0 lg:h-14'

const Shortcut = ({ children }: { children: string }) => (
  <kbd className="absolute top-0.5 right-1.5 font-mono text-[10px] opacity-60 max-lg:hidden">{children}</kbd>
)

interface IconKeyProps {
  button: ConsoleButton
  label: string
  shortcut: string
  icon: LucideIcon
  isActive?: boolean
}

const IconKey = ({ button, label, shortcut, icon: Icon, isActive = false }: IconKeyProps) => (
  <LearnableButton
    button={button}
    title={`${label} (${shortcut})`}
    isActive={isActive}
    className={cn(KEY, 'gap-0.5 aria-pressed:border-destructive aria-pressed:bg-destructive aria-pressed:text-white')}
    onPress={() => pressButton(button)}>
    <Icon className="size-5" />
    <span className="text-xs">{label}</span>
    <Shortcut>{shortcut}</Shortcut>
  </LearnableButton>
)

export const CombinationPanel = ({ saved }: { saved: Combinations }) => {
  const [isOpen, setIsOpen] = useState(false)
  const { combinations, current, is_changed, is_setting, typed_digits } = saved
  const combination = combinations.find(({ number }) => number === current)

  useCombinationKeys()

  const step = (kind: 'previous' | 'next') => (
    <LearnableButton
      button={{ kind }}
      title={t(`combination_${kind}`)}
      className="relative flex h-12 flex-1 items-center justify-center p-0"
      onPress={() => pressButton({ kind })}>
      {kind === 'next' ? <ChevronRightIcon className="size-6" /> : <ChevronLeftIcon className="size-6" />}
      <Shortcut>{kind === 'next' ? '+' : '−'}</Shortcut>
    </LearnableButton>
  )
  const digitKey = (digit: number) => (
    <LearnableButton
      key={digit}
      button={{ kind: 'digit', digit }}
      title={String(digit)}
      className={cn(KEY, 'text-xl font-semibold tabular-nums')}
      onPress={() => pressButton({ kind: 'digit', digit })}>
      {digit}
    </LearnableButton>
  )
  return (
    <div data-combinations className="mx-auto flex w-full max-w-sm flex-col gap-2">
      <div className="flex items-center gap-2">
        {step('previous')}
        <NumberDisplay
          label={t('combinations_title')}
          typedDigits={typed_digits}
          digits={current === null ? '' : formatNumber(current)}
          isDimmed={is_changed}
          onClick={() => setIsOpen(!isOpen)}
        />
        {step('next')}
      </div>
      <div className="flex h-5 items-center justify-center text-xs">
        {is_setting && <span className="truncate text-destructive">{t('combination_set_hint')}</span>}
        {!is_setting && combination && <CombinationName key={combination.number} combination={combination} />}
      </div>
      <div className={cn('grid grid-cols-3 gap-2', !isOpen && 'max-lg:hidden')}>{[1, 2, 3, 4, 5, 6, 7, 8, 9].map(digitKey)}</div>
      <div className="grid grid-cols-3 gap-2">
        <IconKey button={{ kind: 'set' }} label={t('combination_set')} shortcut="*" icon={SaveIcon} isActive={is_setting} />
        {digitKey(0)}
        <IconKey button={{ kind: 'cancel' }} label={t('combination_cancel')} shortcut="Del" icon={EraserIcon} />
      </div>
    </div>
  )
}
