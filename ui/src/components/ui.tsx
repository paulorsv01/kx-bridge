/** The interface's building blocks. Sizes: `md` for the main action, `sm` for the rest. */
import { ExclamationTriangleIcon, XMarkIcon } from '@heroicons/react/16/solid'
import {
  type ComponentProps,
  type ComponentType,
  type ReactNode,
  type SVGProps,
  useEffect,
  useId,
  useRef,
} from 'react'
import type { Tone } from '../domain/printer'
import { t } from '../text'

export type Icon = ComponentType<SVGProps<SVGSVGElement>>

const looks = {
  primary: 'bg-signal text-on-signal hover:bg-[color-mix(in_srgb,var(--signal),#000000_12%)] disabled:bg-ink/10 disabled:text-soft',
  danger: 'bg-fault text-ground hover:bg-fault/85 disabled:bg-ink/10 disabled:text-soft',
  on: 'bg-ink text-ground',
  soft: 'bg-sheet text-ink inset-ring inset-ring-line hover:bg-[color-mix(in_srgb,var(--sheet),var(--ink)_10%)] disabled:text-soft/70 disabled:hover:bg-sheet',
  ghost: 'text-soft hover:bg-ink/8 hover:text-ink disabled:opacity-50',
}

function look(style: keyof typeof looks, size: 'sm' | 'md', icon: boolean, label: boolean) {
  const padding = !label
    ? 'size-12 sm:size-8 pointer-coarse:size-12'
    : size === 'md'
      ? `min-h-12 sm:min-h-10 pointer-coarse:min-h-12 ${icon ? 'pr-4 pl-3' : 'px-4'}`
      : `min-h-12 sm:min-h-8 pointer-coarse:min-h-12 ${icon ? 'pr-3 pl-2' : 'px-3'}`
  return `type-label inline-flex shrink-0 items-center justify-center gap-1.5 rounded-md text-base whitespace-nowrap transition-colors duration-100 sm:text-sm *:[svg]:fill-current ${padding} ${looks[style]}`
}

type Look = { look?: keyof typeof looks; size?: 'sm' | 'md'; icon?: Icon }

export function Button({
  look: style = 'soft',
  size = 'sm',
  icon: Glyph,
  children,
  ...props
}: Look & Omit<ComponentProps<'button'>, 'className'>) {
  return (
    <button type="button" {...props} className={look(style, size, !!Glyph, !!children)}>
      {Glyph && <Glyph className="size-4 shrink-0" aria-hidden="true" />}
      {children}
    </button>
  )
}

export function ButtonLink({
  look: style = 'soft',
  size = 'sm',
  icon: Glyph,
  children,
  ...props
}: Look & Omit<ComponentProps<'a'>, 'className'>) {
  return (
    <a {...props} className={look(style, size, !!Glyph, true)}>
      {Glyph && <Glyph className="size-4 shrink-0" aria-hidden="true" />}
      {children}
    </a>
  )
}

const tones: Record<Tone, string> = {
  neutral: 'bg-soft',
  info: 'bg-signal',
  success: 'bg-done',
  warning: 'bg-heat',
  danger: 'bg-fault',
}

/** A status: always words, with the colour as a second cue. */
export function Status({ tone, children }: { tone: Tone; children: ReactNode }) {
  return (
    <span className="inline-flex items-center gap-2 whitespace-nowrap">
      <span className={`size-2 shrink-0 rounded-full ${tones[tone]}`} aria-hidden="true" />
      {children}
    </span>
  )
}

export function Banner({ tone, title, children }: { tone: 'warning' | 'danger'; title?: string; children?: ReactNode }) {
  const colors = { warning: 'inset-ring-heat *:first:fill-heat', danger: 'inset-ring-fault *:first:fill-fault' }[tone]
  return (
    <div
      role={tone === 'danger' ? 'alert' : 'status'}
      className={`flex min-w-0 gap-3 rounded-lg bg-sheet p-4 text-base/6 text-pretty wrap-anywhere inset-ring-2 sm:text-sm/5 ${colors}`}
    >
      <ExclamationTriangleIcon className="h-lh w-4 shrink-0" aria-hidden="true" />
      <div className="min-w-0">
        {title && <p className="type-label">{title}</p>}
        {children}
      </div>
    </div>
  )
}

export function Progress({ value, label }: { value: number | null; label: string }) {
  return (
    <div
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={value === null ? undefined : Math.floor(value * 100)}
      className="h-1.5 overflow-hidden bg-ink/12"
    >
      <div
        className={`h-full bg-signal ${value === null ? 'w-1/3 animate-indeterminate' : 'w-(--progress)'}`}
        style={{ '--progress': `${(value ?? 0) * 100}%` } as React.CSSProperties}
      />
    </div>
  )
}

/** A native modal: the browser keeps the focus inside and closes it on Escape. */
export function Dialog({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null)
  const id = useId()
  useEffect(() => {
    const dialog = ref.current!
    dialog.showModal()
    return () => dialog.close()
  }, [])
  return (
    <dialog
      ref={ref}
      aria-labelledby={id}
      onCancel={(event) => {
        event.preventDefault()
        onClose()
      }}
      onMouseDown={(event) => event.target === event.currentTarget && onClose()}
      className="m-auto w-full max-w-md rounded-lg bg-sheet text-ink shadow-2xl backdrop:bg-[#10171a]/55 max-sm:mb-0 max-sm:max-w-none max-sm:rounded-b-none dark:shadow-none dark:inset-ring dark:inset-ring-line"
    >
      <div className="flex flex-col gap-5 p-6 max-sm:pb-[max(--spacing(6),env(safe-area-inset-bottom))]">
        <div className="-mr-2 flex items-center justify-between gap-4">
          <h2 id={id} className="type-title min-w-0 text-balance wrap-anywhere">
            {title}
          </h2>
          <Button look="ghost" icon={XMarkIcon} aria-label={t.common.close} onClick={onClose} />
        </div>
        {children}
      </div>
    </dialog>
  )
}

export function Confirm({
  title,
  text,
  action,
  keep,
  onConfirm,
  onClose,
}: {
  title: string
  text: string
  action: string
  keep?: string
  onConfirm: () => void
  onClose: () => void
}) {
  return (
    <Dialog title={title} onClose={onClose}>
      <Note>{text}</Note>
      <div className="flex justify-end gap-2">
        <Button size="md" onClick={onClose}>
          {keep ?? t.common.cancel}
        </Button>
        <Button
          size="md"
          look="danger"
          onClick={() => {
            onConfirm()
            onClose()
          }}
        >
          {action}
        </Button>
      </div>
    </Dialog>
  )
}

const control =
  'min-h-12 w-full rounded-md bg-ground px-3 text-base text-ink inset-ring inset-ring-ink/50 placeholder:text-soft disabled:opacity-50 sm:min-h-10 sm:text-sm pointer-coarse:min-h-12 pointer-coarse:text-base'

/** Text that explains what is next to it. */
export function Note({ children }: { children: ReactNode }) {
  return <p className="text-base/6 text-pretty text-soft sm:text-sm/5">{children}</p>
}

export function Field({ label, children }: { label: string; children: (id: string) => ReactNode }) {
  const id = useId()
  return (
    <div className="flex min-w-0 flex-col gap-2">
      <label htmlFor={id} className="type-label text-base sm:text-sm">
        {label}
      </label>
      {children(id)}
    </div>
  )
}

export const Input = (props: Omit<ComponentProps<'input'>, 'className'>) => <input {...props} className={control} />

export function Select({ children, ...props }: Omit<ComponentProps<'select'>, 'className'>) {
  return (
    <span className="inline-grid w-full grid-cols-[1fr_--spacing(8)]">
      <select
        {...props}
        className={`${control} col-span-full row-start-1 appearance-none pr-8 *:bg-sheet`}
      >
        {children}
      </select>
      <svg
        viewBox="0 0 8 5"
        width="8"
        height="5"
        fill="none"
        aria-hidden="true"
        className="pointer-events-none col-start-2 row-start-1 place-self-center stroke-soft"
      >
        <path d="M.5.5 4 4 7.5.5" />
      </svg>
    </span>
  )
}

export function Checkbox({
  label,
  ...props
}: { label: string } & Omit<ComponentProps<'input'>, 'className' | 'type' | 'id'>) {
  const id = useId()
  return (
    <div className="flex items-center gap-3 text-base/6 sm:text-sm/6">
      <div className="flex shrink-0">
        <span className="group inline-grid size-6 grid-cols-1 sm:size-5">
          <input
            {...props}
            id={id}
            type="checkbox"
            className="col-start-1 row-start-1 appearance-none rounded-sm border border-soft bg-ground checked:border-signal checked:bg-signal disabled:opacity-50 forced-colors:appearance-auto"
          />
          <svg
            viewBox="0 0 14 14"
            fill="none"
            aria-hidden="true"
            className="pointer-events-none col-start-1 row-start-1 size-7/8 self-center justify-self-center stroke-on-signal"
          >
            <path
              d="M3 8L6 11L11 3.5"
              strokeWidth="2"
              strokeLinecap="round"
              strokeLinejoin="round"
              className="group-not-has-checked:opacity-0"
            />
          </svg>
        </span>
      </div>
      <label htmlFor={id} className="flex min-h-12 min-w-0 flex-1 items-center sm:min-h-6 pointer-coarse:min-h-12">
        {label}
      </label>
    </div>
  )
}

export function Toggle({
  label,
  ...props
}: { label: string } & Omit<ComponentProps<'input'>, 'className' | 'type' | 'id'>) {
  const id = useId()
  return (
    <div className="flex min-h-12 items-center justify-between gap-4 text-base/6 sm:min-h-0 sm:text-sm/6 pointer-coarse:min-h-12">
      <label htmlFor={id} className="min-w-0 flex-1">
        {label}
      </label>
      <div className="group relative inline-flex w-12 shrink-0 rounded-full bg-ink/50 p-0.5 outline-offset-2 outline-signal transition-colors duration-100 has-checked:bg-signal has-focus-visible:outline-2 has-disabled:opacity-50 sm:w-10">
        <span className="aspect-square w-1/2 rounded-full bg-sheet transition-transform duration-100 group-has-checked:translate-x-full dark:bg-ground" />
        <input
          {...props}
          id={id}
          type="checkbox"
          role="switch"
          className="absolute inset-0 size-full appearance-none focus:outline-hidden"
        />
      </div>
    </div>
  )
}

/** One choice out of a few, as native radio buttons. */
export function Segmented<V extends string>({
  label,
  options,
  value,
  onChange,
  disabled,
}: {
  label: string
  options: Record<V, string>
  value: V | null
  onChange: (value: V) => void
  disabled?: boolean
}) {
  const name = useId()
  return (
    <fieldset
      disabled={disabled}
      aria-label={label}
      className="flex max-w-full shrink-0 overflow-x-auto rounded-md bg-ink/8 p-0.5 [scrollbar-width:none] disabled:opacity-50"
    >
      {(Object.entries(options) as [V, string][]).map(([option, text]) => (
        <label
          key={option}
          className="type-label relative flex min-h-11 flex-auto items-center justify-center rounded-[calc(var(--radius-md)-2px)] px-3 text-base whitespace-nowrap text-soft outline-signal transition-colors duration-100 has-checked:bg-ink has-checked:text-ground has-focus-visible:outline-2 has-focus-visible:outline-offset-2 sm:min-h-8 sm:text-sm pointer-coarse:min-h-11"
        >
          <input
            type="radio"
            name={name}
            value={option}
            checked={value === option}
            onChange={() => onChange(option)}
            className="absolute inset-0 appearance-none focus:outline-hidden"
          />
          <span className="max-w-48 truncate">{text}</span>
        </label>
      ))}
    </fieldset>
  )
}

export function Page({ title, action, children }: { title: string; action?: ReactNode; children: ReactNode }) {
  return (
    <>
      <div className="flex min-h-12 flex-wrap items-center justify-between gap-x-4 gap-y-3 sm:min-h-10">
        <h1 className="type-display min-w-0 text-balance wrap-anywhere">{title}</h1>
        {action}
      </div>
      {children}
    </>
  )
}

export function Section({ title, action, children }: { title: string; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="flex min-w-0 flex-col gap-4">
      <div className="flex min-h-8 items-center justify-between gap-4">
        <h2 className="type-title">{title}</h2>
        {action}
      </div>
      {children}
    </section>
  )
}

export function Empty({ title, text, action }: { title: string; text?: string; action?: ReactNode }) {
  return (
    <div className="flex flex-col items-start gap-4 py-6">
      <div className="flex flex-col gap-1">
        <p className="type-title">{title}</p>
        {text && <Note>{text}</Note>}
      </div>
      {action}
    </div>
  )
}

/** What matters most, in the colour of the filament. It joins the header at the top of a workspace's side. */
export const Readout = ({ children }: { children: ReactNode }) => (
  <div className="on-filament -mx-4 -mt-4 flex flex-col gap-5 px-4 pt-5 pb-6 sm:-mx-6 sm:-mt-6 sm:px-6">
    {children}
  </div>
)

/** Rows on a sheet, with a line between them. */
export function List({ children }: { children: ReactNode }) {
  return (
    <ul role="list" className="divide-y divide-line overflow-hidden rounded-lg bg-sheet">
      {children}
    </ul>
  )
}

/** Term and value pairs. */
export function Facts({ items }: { items: [string, ReactNode][] }) {
  return (
    <dl className="divide-y divide-line text-base/6 sm:text-sm/5">
      {items.map(([term, value]) => (
        <div key={term} className="flex justify-between gap-6 py-2.5 first:pt-0 last:pb-0">
          <dt className="type-caption shrink-0 text-soft">{term}</dt>
          <dd className="type-label min-w-0 text-right wrap-anywhere tabular-nums">{value}</dd>
        </div>
      ))}
    </dl>
  )
}

export function Loading() {
  return (
    <p role="status" className="text-base text-soft sm:text-sm">
      {t.common.loading}…
    </p>
  )
}
