import { AdjustmentsHorizontalIcon, ClockIcon, FolderIcon, PrinterIcon } from '@heroicons/react/16/solid'
import { QueryClient, QueryClientProvider, useQuery } from '@tanstack/react-query'
import { StrictMode, useCallback, useEffect, useRef, useState } from 'react'
import { ApiError, api, token } from './api/client'
import { usePrinter } from './api/hooks'
import { keys, LiveProvider, useBridgeReachable } from './api/live'
import type { PrinterErrorEvent } from './api/types'
import { LoadError } from './components/errors'
import { ToastProvider, useToast } from './components/toasts'
import { Banner, Button, Field, type Icon, Input, Loading, Note, Status } from './components/ui'
import { linkTone, phaseTone } from './domain/printer'
import { Files } from './pages/files'
import { Events, History } from './pages/history'
import { Job } from './pages/job'
import { Panel } from './pages/panel'
import { EditJob, Prepare } from './pages/prepare'
import { Settings } from './pages/settings'
import { href, type Route, useRoute } from './route'
import { t } from './text'

const refused = (error: unknown) => error instanceof ApiError && error.problem.status === 401

export function createClient() {
  return new QueryClient({
    defaultOptions: {
      queries: {
        // The stream keeps the cache current.
        staleTime: 60_000,
        retry: (count, error) => count < 2 && !(error instanceof ApiError && error.problem.status < 500),
      },
    },
  })
}

export function App({ client }: { client: QueryClient }) {
  return (
    <StrictMode>
      <QueryClientProvider client={client}>
        <ToastProvider>
          <Gate />
        </ToastProvider>
      </QueryClientProvider>
    </StrictMode>
  )
}

/** OrcaSlicer's Device tab authenticates by itself, so ask only once the bridge refuses. */
function Gate() {
  const system = useQuery({ queryKey: keys.system, queryFn: api.system })
  const toast = useToast()
  const onError = useCallback(
    (error: PrinterErrorEvent) =>
      toast({ id: error.error_id, text: t.events.kind[error.kind], detail: error.message }),
    [toast],
  )
  if (refused(system.error)) return <SignIn onSignIn={() => void system.refetch()} failed={!!token.get()} />
  if (system.isPending) {
    return (
      <div className="p-6">
        <Loading />
      </div>
    )
  }
  if (!system.data) {
    return (
      <div className="max-w-md p-6">
        <LoadError error={system.error} onRetry={() => void system.refetch()} />
      </div>
    )
  }
  return (
    <LiveProvider onError={onError}>
      <Shell />
    </LiveProvider>
  )
}

function SignIn({ onSignIn, failed }: { onSignIn: () => void; failed: boolean }) {
  const [value, setValue] = useState('')
  return (
    <main className="flex min-h-dvh items-center justify-center p-6">
      <form
        className="flex w-full max-w-sm flex-col gap-6"
        onSubmit={(event) => {
          event.preventDefault()
          token.set(value.trim())
          onSignIn()
        }}
      >
        <div className="flex flex-col gap-3">
          <h1 className="type-display text-balance">{t.token.title}</h1>
          <Note>{t.token.text}</Note>
        </div>
        {failed && <Banner tone="danger">{t.token.refused}</Banner>}
        <Field label={t.token.label}>
          {(id) => (
            <Input
              id={id}
              name="token"
              type="password"
              autoComplete="current-password"
              required
              value={value}
              onChange={(event) => setValue(event.target.value)}
            />
          )}
        </Field>
        <Button size="md" look="primary" type="submit">
          {t.token.submit}
        </Button>
      </form>
    </main>
  )
}

const pages: { page: 'panel' | 'files' | 'history' | 'settings'; icon: Icon }[] = [
  { page: 'panel', icon: PrinterIcon },
  { page: 'files', icon: FolderIcon },
  { page: 'history', icon: ClockIcon },
  { page: 'settings', icon: AdjustmentsHorizontalIcon },
]

/** The place of each page in the navigation. */
const parents: Record<Route['page'], (typeof pages)[number]['page'] | null> = {
  panel: 'panel',
  files: 'files',
  prepare: 'files',
  edit: 'files',
  // A job is on the printer's page while it waits or prints, and in the history after.
  job: null,
  history: 'history',
  events: 'history',
  settings: 'settings',
}

function Shell() {
  const route = useRoute()
  const reachable = useBridgeReachable()
  const { data: state } = usePrinter()
  const { data: update } = useQuery({ queryKey: keys.update, queryFn: api.update })
  const main = useRef<HTMLElement>(null)
  const place = href(route)
  const first = useRef(place)
  useEffect(() => {
    // A new page: start at its top, and tell a screen reader about it.
    if (first.current === place) return
    first.current = place
    scrollTo(0, 0)
    main.current?.focus({ preventScroll: true })
  }, [place])

  const online = state?.link.status === 'online'
  const current = parents[route.page]

  return (
    <div className="mx-auto flex min-h-dvh max-w-[90rem] flex-col">
      <header className="flex items-center justify-between gap-6 px-4 pt-[max(--spacing(4),env(safe-area-inset-top))] pb-4 sm:px-6 lg:px-10">
        <div className="flex min-w-0 flex-wrap items-baseline gap-x-4">
          <a href="#/" className="type-title">
            {state?.printer.name ?? 'KX-Bridge'}
          </a>
          {state && (
            <p className="text-base text-soft sm:text-sm">
              <Status tone={online ? phaseTone[state.printer.phase] : linkTone[state.link.status]}>
                {online ? t.phase[state.printer.phase] : t.link.status[state.link.status]}
              </Status>
            </p>
          )}
        </div>
        <nav
          aria-label={t.nav.label}
          className="max-md:fixed max-md:inset-x-0 max-md:bottom-0 max-md:z-2 max-md:border-t max-md:border-line max-md:bg-sheet max-md:pb-[env(safe-area-inset-bottom)]"
        >
          <ul role="list" className="flex max-md:justify-around md:gap-1">
            {pages.map(({ page, icon: Glyph }) => (
              <li key={page} className="max-md:min-w-0 max-md:flex-1">
                <a
                  href={href({ page })}
                  aria-current={current === page ? 'page' : undefined}
                  className="type-label group relative flex items-center gap-2 text-soft transition-colors duration-100 hover:text-ink aria-[current]:text-ink max-md:min-h-14 max-md:flex-col max-md:justify-center max-md:gap-1 max-md:text-xs max-md:-outline-offset-2 md:min-h-10 md:px-3 md:text-sm"
                >
                  <span
                    className="absolute inset-x-3 bottom-0 h-0.75 bg-ink opacity-0 group-aria-[current]:opacity-100 max-md:top-0 max-md:bottom-auto"
                    aria-hidden="true"
                  />
                  <Glyph className="size-5 shrink-0 fill-current md:hidden" aria-hidden="true" />
                  <span className="max-w-full truncate">{t.nav[page]}</span>
                  {page === 'settings' && update?.update_available && (
                    <span
                      role="img"
                      aria-label={t.settings.updateAvailable}
                      className="size-2 shrink-0 rounded-full bg-live max-md:absolute max-md:top-2 max-md:ml-8"
                    />
                  )}
                </a>
              </li>
            ))}
          </ul>
        </nav>
      </header>
      <main
        ref={main}
        tabIndex={-1}
        className="flex min-w-0 flex-1 flex-col gap-8 px-4 pt-2 pb-28 outline-hidden sm:px-6 md:pb-12 lg:px-10"
      >
        {!reachable && <Banner tone="danger">{t.link.bridgeLost}</Banner>}
        <Content key={place} route={route} />
      </main>
    </div>
  )
}

function Content({ route }: { route: Route }) {
  switch (route.page) {
    case 'panel':
      return <Panel />
    case 'files':
      return <Files />
    case 'prepare':
      return <Prepare id={route.id} />
    case 'edit':
      return <EditJob id={route.id} />
    case 'job':
      return <Job id={route.id} />
    case 'history':
      return <History />
    case 'events':
      return <Events />
    case 'settings':
      return <Settings />
  }
}
