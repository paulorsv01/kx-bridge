import { XMarkIcon } from '@heroicons/react/16/solid'
import { createContext, type ReactNode, useCallback, useContext, useRef, useState } from 'react'
import { t } from '../text'

type Toast = { id: string; text: string; detail?: string; tone?: 'success' }
/** Showing an `id` again does nothing while it is on screen. */
type Show = (toast: Omit<Toast, 'id'> & { id?: string }) => void

const Toasts = createContext<Show>(() => {})
export const useToast = () => useContext(Toasts)

export function ToastProvider({ children }: { children: ReactNode }) {
  const [toasts, setToasts] = useState<Toast[]>([])
  const count = useRef(0)
  const close = useCallback((id: string) => setToasts((shown) => shown.filter((toast) => toast.id !== id)), [])
  const show = useCallback<Show>(
    ({ id = `toast-${count.current++}`, ...toast }) => {
      setToasts((shown) => (shown.some((known) => known.id === id) ? shown : [...shown.slice(-2), { id, ...toast }]))
      setTimeout(() => close(id), 10_000)
    },
    [close],
  )
  return (
    <Toasts value={show}>
      {children}
      <div
        role="status"
        className="pointer-events-none fixed inset-x-4 bottom-4 z-10 flex flex-col items-end gap-2 max-md:bottom-[calc(--spacing(18)+env(safe-area-inset-bottom))]"
      >
        {toasts.map(({ id, text, detail, tone }) => (
          <div
            key={id}
            className="pointer-events-auto flex w-full max-w-sm items-start gap-3 rounded-lg bg-ink py-3 pr-2 pl-4 text-ground shadow-xl dark:shadow-none"
          >
            <span
              className={`mt-2 size-2 shrink-0 rounded-full sm:mt-1.5 ${tone === 'success' ? 'bg-emerald-400 dark:bg-emerald-600' : 'bg-red-400 dark:bg-red-600'}`}
              aria-hidden="true"
            />
            <div className="min-w-0 flex-1 text-base/6 wrap-anywhere sm:text-sm/5">
              <p className="type-label">{text}</p>
              {detail && detail !== text && <p className="opacity-80">{detail}</p>}
            </div>
            <button
              type="button"
              aria-label={t.common.close}
              onClick={() => close(id)}
              className="flex size-12 shrink-0 items-center justify-center rounded-md hover:bg-ground/15 sm:size-8"
            >
              <XMarkIcon className="size-4 fill-current" aria-hidden="true" />
            </button>
          </div>
        ))}
      </div>
    </Toasts>
  )
}
