import { useEffect, useState } from 'react'
import { matchJaitDestination, type JaitDestinationId } from '@jait/shared'
import { URL_SEARCH_CHANGE } from './useUrlSearchState'

export function useJaitDestination<Id extends JaitDestinationId>(id: Id) {
  const [location, setLocation] = useState(() => typeof window === 'undefined' ? '' : window.location.href)
  useEffect(() => {
    const restore = () => setLocation(window.location.href)
    window.addEventListener('popstate', restore)
    window.addEventListener(URL_SEARCH_CHANGE, restore)
    restore()
    return () => {
      window.removeEventListener('popstate', restore)
      window.removeEventListener(URL_SEARCH_CHANGE, restore)
    }
  }, [])
  return location ? matchJaitDestination(id, new URL(location)) : null
}
