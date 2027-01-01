import { useEffect } from 'react'

const KEEPS_ITS_KEYS = 'input:not([type=checkbox], [type=range], [data-keypad]), textarea, select, [contenteditable=true]'
const OPEN_ABOVE_THE_PAGE = '[role=dialog], [role=alertdialog], [role=listbox]'

/** Calls `onKey`, which has to stay the same, for the keys that nothing else on the page needs. */
export const useShortcuts = (onKey: (event: KeyboardEvent) => void) =>
  useEffect(() => {
    const handle = (event: KeyboardEvent) => {
      if (event.ctrlKey || event.metaKey || event.altKey || event.repeat || event.defaultPrevented) return
      if (event.target instanceof Element && event.target.matches(KEEPS_ITS_KEYS)) return
      if (!document.querySelector(OPEN_ABOVE_THE_PAGE)) onKey(event)
    }
    addEventListener('keydown', handle)
    return () => removeEventListener('keydown', handle)
  }, [onKey])
