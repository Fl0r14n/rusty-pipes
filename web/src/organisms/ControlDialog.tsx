import { XIcon } from 'lucide-react'
import { type ReactNode, useEffect } from 'react'
import { Button } from '../atoms/button'
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '../atoms/dialog'
import { attempt } from '../lib/actions'
import { api, type Control, type LearnedPart } from '../lib/api'
import { cancelControlLearning, startControlLearning, useConnection } from '../lib/connection'
import { t } from '../lib/i18n'
import { findLearned, nameOfKey } from '../lib/learned'
import { useControls } from '../lib/queries'
import type { Action } from './ActionDialog'

const MODIFIERS = ['Shift', 'Control', 'Alt', 'AltGraph', 'Meta', 'CapsLock', 'NumLock']

const learnKey = (event: KeyboardEvent) => {
  if (event.repeat || event.ctrlKey || event.metaKey || MODIFIERS.includes(event.key)) return
  event.preventDefault()
  // The dialog would close, or press the button that has the focus
  event.stopPropagation()
  if (event.key === 'Escape') cancelControlLearning()
  else void attempt(() => api.learnKey(nameOfKey(event.key)), 'err_learn_fmt')
}

interface ControlDialogProps {
  control: Control
  title: string
  description?: ReactNode
  moreActions?: Action[]
  onClose: () => void
}

export const ControlDialog = ({ control, title, description, moreActions = [], onClose }: ControlDialogProps) => {
  const { controlLearning: learning } = useConnection()
  const { data: controls = [] } = useControls()
  const learned = findLearned(controls, control)
  const isWaiting = learning?.state === 'waiting' || learning?.state === 'refused'

  useEffect(() => {
    if (!isWaiting) return
    addEventListener('keydown', learnKey, { capture: true })
    return () => removeEventListener('keydown', learnKey, { capture: true })
  }, [isWaiting])
  useEffect(() => cancelControlLearning, [])

  const clear = (part?: LearnedPart) => void attempt(() => api.clearControl(control, part), 'err_clear_fmt')
  const line = (label: string, value: string | null | undefined, part: LearnedPart) => (
    <div className="flex h-10 items-center gap-3 px-3">
      <dt className="w-20 shrink-0 text-sm text-muted-foreground">{label}</dt>
      <dd className="min-w-0 flex-1 truncate font-medium" title={value ?? undefined}>
        {value || <span className="text-muted-foreground">–</span>}
      </dd>
      {value && (
        <Button variant="ghost" size="icon-sm" aria-label={`${t('btn_clear')} ${label}`} onClick={() => clear(part)}>
          <XIcon />
        </Button>
      )}
    </div>
  )

  return (
    <Dialog open onOpenChange={onClose}>
      <DialogContent className="max-h-[calc(100dvh-2rem)] overflow-y-auto sm:max-w-sm" aria-describedby={undefined}>
        <DialogHeader className="pr-6 text-left">
          <DialogTitle>{title}</DialogTitle>
          {description && <DialogDescription>{description}</DialogDescription>}
        </DialogHeader>
        <dl className="divide-y rounded-md border">
          {line('MIDI', learned?.events.join(' / '), 'events')}
          {line(t('binding_key'), learned?.key, 'key')}
        </dl>
        {learning && (
          <output className="text-sm">
            {learning.state === 'conflict' ? (
              t('learn_conflict_fmt', { input: learning.input ?? '', name: learning.detail ?? '' })
            ) : (
              <>
                {learning.detail && <p className="mb-2 text-destructive">{learning.detail}</p>}
                <span className="flex items-center gap-2">
                  <span className="size-2.5 shrink-0 animate-pulse rounded-full bg-primary" />
                  {t('learn_control_waiting')}
                </span>
              </>
            )}
          </output>
        )}
        <DialogFooter className="flex-row *:flex-1">
          {learning ? (
            <>
              {learning.state === 'conflict' && (
                <Button onClick={() => void attempt(api.confirmLearning, 'err_learn_fmt')}>{t('learn_use_here')}</Button>
              )}
              <Button variant="secondary" onClick={cancelControlLearning}>
                {t('modal_btn_cancel')}
              </Button>
            </>
          ) : (
            <>
              <Button onClick={() => void startControlLearning(control)}>{t('btn_learn')}</Button>
              <Button variant="secondary" disabled={!learned} onClick={() => clear()}>
                {t('btn_clear')}
              </Button>
            </>
          )}
        </DialogFooter>
        {moreActions.length > 0 && !learning && (
          <div className="flex flex-wrap gap-2 border-t pt-3 *:flex-1">
            {moreActions.map(({ label, onSelect, variant }) => (
              <Button
                key={label}
                variant="ghost"
                className={variant === 'destructive' ? 'text-destructive' : ''}
                onClick={() => {
                  onClose()
                  onSelect()
                }}>
                {label}
              </Button>
            ))}
          </div>
        )}
      </DialogContent>
    </Dialog>
  )
}
