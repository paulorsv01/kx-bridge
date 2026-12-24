import { CheckCircleIcon, ExclamationTriangleIcon, XMarkIcon } from '@heroicons/react/16/solid'
import { useQueryClient } from '@tanstack/react-query'
import { createContext, type ReactNode, useCallback, useContext, useEffect, useRef, useState } from 'react'
import { t } from '../text'
import { useEvents } from './events'

type Toast = { id: string; text: string; detail?: string; tone?: 'success' }
/** A printer error comes with its own `id`. Anything else answers the user's last action. */
type Show = (toast: Omit<Toast, 'id'> & { id?: string }) => void

const Toasts = createContext<Show>(() => {})
export const useToast = () => useContext(Toasts)

const answers = new Set(['answer', 'unreachable'])

export function ToastProvider({ children }: { children: ReactNode }) {
  const client = useQueryClient()
  const [toasts, setToasts] = useState<Toast[]>([])
  const [held, setHeld] = useState(false)
  const region = useRef<HTMLDivElement>(null)

  const show = useCallback<Show>(
    ({ id = 'answer', ...toast }) => setToasts((shown) => [...shown.filter((known) => known.id !== id), { id, ...toast }]),
    [],
  )

  // The next action makes the answer to the last one old.
  useEffect(
    () =>
      client.getMutationCache().subscribe((event) => {
        if (event.type === 'updated' && event.action.type === 'pending') {
          setToasts((shown) => (shown.some(({ id }) => answers.has(id)) ? shown.filter(({ id }) => !answers.has(id)) : shown))
        }
      }),
    [client],
  )

  // The log knows which errors were solved.
  const { data: log } = useEvents(toasts.some(({ id }) => !answers.has(id)))
  const solved = new Set(
    log?.flatMap(({ type, data }) => (type === 'printer.error' && data.state === 'cleared' ? [data.error_id] : [])),
  )
  const open = toasts.filter(({ id }) => !solved.has(id))
  const newest = open.at(-1)

  const stay = newest?.tone === 'success' ? 4_000 : 10_000
  useEffect(() => {
    if (!toasts.length || held) return
    const timer = setTimeout(() => setToasts([]), stay)
    return () => clearTimeout(timer)
  }, [toasts, held, stay])

  // A modal dialog covers everything that entered the top layer before it. Old web views have no popovers.
  useEffect(() => {
    if (!newest) return
    region.current?.hidePopover?.()
    region.current?.showPopover?.()
  }, [newest])

  return (
    <Toasts value={show}>
      {children}
      <div
        ref={region}
        role="status"
        popover="manual"
        // Away from the main action: the foot of the side column, which on phones stands above the navigation.
        className="pointer-events-none fixed inset-auto z-10 m-0 block overflow-visible bg-transparent max-md:inset-x-3 max-md:w-auto max-md:bottom-[calc(--spacing(37)+env(safe-area-inset-bottom))] md:bottom-4 md:left-4 md:w-sm"
      >
        {newest && (
          <div
            key={newest.id}
            onPointerEnter={() => setHeld(true)}
            onPointerLeave={() => setHeld(false)}
            onFocus={() => setHeld(true)}
            onBlur={() => setHeld(false)}
            className="pointer-events-auto flex items-start gap-3 rounded-lg bg-ink py-2 pr-2 pl-4 text-ground shadow-xl dark:shadow-none"
          >
            <span className="flex h-12 items-center sm:h-8" aria-hidden="true">
              {newest.tone === 'success' ? (
                <CheckCircleIcon className="size-4 fill-current" />
              ) : (
                <ExclamationTriangleIcon className="size-4 fill-current" />
              )}
            </span>
            <div className="min-w-0 flex-1 py-3 text-base/6 wrap-anywhere sm:py-1.5 sm:text-sm/5">
              <p className="type-label">{newest.text}</p>
              {newest.detail && newest.detail !== newest.text && <p className="opacity-80">{newest.detail}</p>}
              {open.length > 1 && <p className="opacity-80">{t.common.others(open.length - 1)}</p>}
            </div>
            <button
              type="button"
              aria-label={t.common.close}
              onClick={() => {
                setHeld(false)
                setToasts(open.slice(0, -1))
              }}
              className="flex size-12 shrink-0 items-center justify-center rounded-md outline-current hover:bg-ground/15 sm:size-8"
            >
              <XMarkIcon className="size-4 fill-current" aria-hidden="true" />
            </button>
          </div>
        )}
      </div>
    </Toasts>
  )
}
