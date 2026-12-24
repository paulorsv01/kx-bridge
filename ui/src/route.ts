import { useSyncExternalStore } from 'react'

/** The bridge serves one document, so the page lives after the `#`. */
export type Route =
  | { page: 'panel' | 'files' | 'history' | 'events' | 'settings' }
  | { page: 'prepare' | 'edit' | 'job'; id: string }

export function parseRoute(hash: string): Route {
  const [page, id] = hash.replace(/^#\/?/, '').split('/')
  if ((page === 'prepare' || page === 'edit' || page === 'job') && id) return { page, id }
  if (page === 'files' || page === 'history' || page === 'events' || page === 'settings') return { page }
  return { page: 'panel' }
}

export const href = (route: Route) =>
  route.page === 'panel' ? '#/' : 'id' in route ? `#/${route.page}/${route.id}` : `#/${route.page}`

export const go = (route: Route) => {
  location.hash = href(route)
}

function subscribe(onChange: () => void) {
  addEventListener('hashchange', onChange)
  return () => removeEventListener('hashchange', onChange)
}

export const useRoute = () => parseRoute(useSyncExternalStore(subscribe, () => location.hash))
