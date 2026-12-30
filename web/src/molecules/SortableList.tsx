import { DragDropProvider, KeyboardSensor, PointerSensor } from '@dnd-kit/react'
import { isSortable } from '@dnd-kit/react/sortable'
import type { ReactNode } from 'react'

interface SortableListProps {
  onMove: (from: number, to: number) => void
  onDragging?: ((isDragging: boolean) => void) | undefined
  children: ReactNode
}

// Only the handles can be dragged, so that a finger doesn't have to rest on them first
const SENSORS = [PointerSensor.configure({ activationConstraints: () => undefined }), KeyboardSensor]

export const SortableList = ({ onMove, onDragging, children }: SortableListProps) => (
  <DragDropProvider
    sensors={SENSORS}
    onDragStart={() => onDragging?.(true)}
    onDragEnd={({ operation: { source }, canceled }) => {
      onDragging?.(false)
      if (canceled || !isSortable(source) || source.index === source.initialIndex) return
      onMove(source.initialIndex, source.index)
    }}>
    {children}
  </DragDropProvider>
)
