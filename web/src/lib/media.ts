import { useSyncExternalStore } from 'react'

const wide = matchMedia('(min-width: 64rem)')

const subscribe = (onChange: () => void) => {
  wide.addEventListener('change', onChange)
  return () => wide.removeEventListener('change', onChange)
}

export const useIsWide = () => useSyncExternalStore(subscribe, () => wide.matches)
