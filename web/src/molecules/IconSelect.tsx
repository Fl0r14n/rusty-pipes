import type { ReactNode } from 'react'
import { Select, SelectContent, SelectItem, SelectTrigger } from '../atoms/select'
import type { Choice } from './SelectSetting'

interface IconSelectProps<T extends string> {
  label: string
  icon: ReactNode
  value: T
  choices: Choice<T>[]
  onSelect: (value: T) => void
}

export const IconSelect = <T extends string>({ label, icon, value, choices, onSelect }: IconSelectProps<T>) => (
  <Select
    value={value}
    onValueChange={next => {
      const choice = choices.find(other => other.value === next)
      if (choice) onSelect(choice.value)
    }}>
    <SelectTrigger aria-label={label} title={label} className="size-9 justify-center p-0 [&>svg]:text-foreground [&>svg:last-child]:hidden">
      {icon}
    </SelectTrigger>
    <SelectContent position="popper" align="end">
      {choices.map(choice => (
        <SelectItem key={choice.value} value={choice.value}>
          {choice.label}
        </SelectItem>
      ))}
    </SelectContent>
  </Select>
)
