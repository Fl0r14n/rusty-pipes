import { MenuIcon } from 'lucide-react'
import type { Ref } from 'react'
import { Button } from '../atoms/button'

export const DragHandle = ({ label, name, ref }: { label: string; name: string; ref: Ref<HTMLButtonElement> }) => (
  <Button
    ref={ref}
    type="button"
    variant="ghost"
    size="icon"
    className="cursor-grab touch-none active:cursor-grabbing"
    title={label}
    aria-label={`${label}: ${name}`}>
    <MenuIcon />
  </Button>
)
