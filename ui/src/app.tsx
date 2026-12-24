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
import { href, parseRoute, type Route, useRoute } from './route'
import { format, t } from './text'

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

/** The printer's page and the job's own page say what stopped a print. */
function isOnPage({ kind, job_id }: PrinterErrorEvent) {
  if (kind !== 'print_paused_by_printer' && kind !== 'print_failed') return false
  const route = parseRoute(location.hash)
  return route.page === 'panel' || (route.page === 'job' && route.id === job_id)
}

/** OrcaSlicer's Device tab authenticates by itself, so ask only once the bridge refuses. */
function Gate() {
  const system = useQuery({ queryKey: keys.system, queryFn: api.system })
  const toast = useToast()
  const onError = useCallback(
    (error: PrinterErrorEvent) => {
      if (!isOnPage(error)) toast({ id: error.error_id, text: t.events.kind[error.kind], detail: error.message })
    },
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
  job: null,
  history: 'history',
  events: 'history',
  settings: 'settings',
}

/** These fill the window with the plate. */
const workspaces: ReadonlySet<Route['page']> = new Set(['panel', 'prepare', 'edit', 'job'])

/** On the machine, the X of its name is red. */
function Badge({ name }: { name: string }) {
  if (!name.endsWith(' X')) return name
  return (
    <>
      {name.slice(0, -1)}
      <span className="text-badge">X</span>
    </>
  )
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
  const jobId = route.page === 'job' ? route.id : null
  const { data: job } = useQuery({ queryKey: keys.job(jobId ?? ''), queryFn: () => api.job(jobId!), enabled: jobId !== null })
  // A job is on the printer's page while it waits or prints, and in the history after.
  const current = parents[route.page] ?? (job && (job.ended_at ? 'history' : 'panel'))
  const isWorkspace = workspaces.has(route.page)
  const progress = online && state.active_job_id ? state.progress : null

  return (
    <div className={`flex min-h-dvh flex-col ${isWorkspace ? 'md:h-dvh' : ''}`}>
      <header className="flex items-center justify-between gap-6 border-b border-line bg-sheet px-4 pt-[max(--spacing(3),env(safe-area-inset-top))] pb-3 sm:px-6">
        <div className="flex min-w-0 flex-wrap items-baseline gap-x-4">
          <a href="#/" className="type-title">
            <Badge name={state?.printer.name ?? 'KX-Bridge'} />
          </a>
          {state && (
            <p className="text-base text-soft sm:text-sm">
              <Status tone={online ? phaseTone[state.printer.phase] : linkTone[state.link.status]}>
                {online ? t.phase[state.printer.phase] : t.link.status[state.link.status]}
              </Status>
              {progress && route.page !== 'panel' && (
                <a href="#/" className="type-label relative ml-2 text-ink after:absolute after:inset-x-0 after:-inset-y-3 tabular-nums underline decoration-ink/25 underline-offset-4 hover:decoration-ink">
                  {[
                    format.percent(progress.fraction),
                    progress.remaining_s !== null && t.panel.left(format.duration(progress.remaining_s)),
                  ]
                    .filter(Boolean)
                    .join(', ')}
                </a>
              )}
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
                  className="type-label group relative flex items-center gap-2 text-soft transition-colors duration-100 hover:text-ink aria-[current]:text-ink max-md:min-h-14 max-md:flex-col max-md:justify-center max-md:gap-0.5 max-md:text-sm max-md:-outline-offset-2 md:min-h-10 md:px-3 md:text-sm"
                >
                  <span
                    className="absolute inset-x-3 -bottom-3 h-0.75 bg-signal opacity-0 group-aria-[current]:opacity-100 max-md:top-0 max-md:bottom-auto"
                    aria-hidden="true"
                  />
                  <Glyph className="size-5 shrink-0 fill-current md:hidden" aria-hidden="true" />
                  <span className="max-w-full truncate">{t.nav[page]}</span>
                  {page === 'settings' && update?.update_available && (
                    <span
                      role="img"
                      aria-label={t.settings.updateAvailable}
                      className="size-2 shrink-0 rounded-full bg-signal max-md:absolute max-md:top-2 max-md:ml-8"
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
        className={`flex min-w-0 flex-1 flex-col outline-hidden ${
          isWorkspace
            ? 'max-md:pb-[calc(3.5rem+env(safe-area-inset-bottom))] md:min-h-0'
            : 'mx-auto w-full max-w-6xl gap-8 px-4 pt-6 pb-28 sm:px-6 sm:pt-8 md:pb-16'
        }`}
      >
        {!reachable && (
          <div className={isWorkspace ? 'p-3' : ''}>
            <Banner tone="danger">{t.link.bridgeLost}</Banner>
          </div>
        )}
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
