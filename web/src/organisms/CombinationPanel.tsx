import { cn } from 'cn'
import { ChevronLeftIcon, ChevronRightIcon, EraserIcon, type LucideIcon, SaveIcon } from 'lucide-react'
import type { Combinations, ConsoleButton } from '../lib/api'
import { pressButton, useCombinationKeys } from '../lib/combinations'
import { formatNumber } from '../lib/format'
import { t } from '../lib/i18n'
import { useIsWide } from '../lib/media'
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
    <span className="max-w-full truncate px-0.5 text-xs">{label}</span>
    <Shortcut>{shortcut}</Shortcut>
  </LearnableButton>
)

export const CombinationPanel = ({ saved }: { saved: Combinations }) => {
  const isWide = useIsWide()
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
  const setKey = <IconKey button={{ kind: 'set' }} label={t('combination_set')} shortcut="*" icon={SaveIcon} isActive={is_setting} />
  const cancelKey = <IconKey button={{ kind: 'cancel' }} label={t('combination_cancel')} shortcut="Del" icon={EraserIcon} />
  const display = (
    <NumberDisplay
      label={t('combinations_title')}
      typedDigits={typed_digits}
      digits={current === null ? '' : formatNumber(current)}
      isDimmed={is_changed}
      onDigit={digit => pressButton({ kind: 'digit', digit })}
      onBackspace={() => pressButton({ kind: 'backspace' })}
    />
  )
  const line = is_setting ? (
    <span className="truncate text-destructive">{t('combination_set_hint')}</span>
  ) : (
    combination && <CombinationName key={combination.number} combination={combination} />
  )
  if (!isWide) {
    return (
      <div data-combinations className="mx-auto flex w-full max-w-md flex-col gap-1.5">
        {line && <div className="flex h-5 items-center justify-center text-xs">{line}</div>}
        <div className="flex items-center gap-1.5 *:not-[.group]:min-w-0 *:not-[.group]:flex-1">
          {setKey}
          {step('previous')}
          {display}
          {step('next')}
          {cancelKey}
        </div>
      </div>
    )
  }
  return (
    <div data-combinations className="flex flex-col gap-2">
      <div className="flex items-center gap-2">
        {step('previous')}
        {display}
        {step('next')}
      </div>
      <div className="flex h-5 items-center justify-center text-xs">{line}</div>
      <div className="grid grid-cols-3 gap-2">
        {[1, 2, 3, 4, 5, 6, 7, 8, 9].map(digitKey)}
        {setKey}
        {digitKey(0)}
        {cancelKey}
      </div>
    </div>
  )
}
