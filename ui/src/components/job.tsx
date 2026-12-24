/** Pieces shared by the pages that show jobs and files. */
import { PauseIcon, PlayIcon, StopIcon } from '@heroicons/react/16/solid'
import { useQuery } from '@tanstack/react-query'
import { type ReactNode, useId, useState } from 'react'
import { api } from '../api/client'
import { useAction, useImage, usePrinter } from '../api/hooks'
import { keys } from '../api/live'
import type { FilamentSlot, Job, JobError, PrinterState } from '../api/types'
import { isPrinting, jobTone, printControls } from '../domain/printer'
import { href } from '../route'
import { t } from '../text'
import { explain, HelpLink } from './errors'
import { slotName } from './spool'
import { Banner, Button, Checkbox, Confirm, Dialog, Note, Status } from './ui'

/** The part on the plate, or the kind of file while there is nothing to see. */
export function Thumbnail({ path, kind = '' }: { path: string | null; kind?: string }) {
  const src = useImage(path)
  return (
    <span className="flex size-16 shrink-0 items-center justify-center overflow-hidden rounded-md bg-plate p-1">
      {src ? (
        // The light edge keeps a dark part apart from the plate.
        <img src={src} alt="" className="size-full object-contain drop-shadow-[0_0_1px_rgb(255_255_255/0.7)]" />
      ) : (
        <span className="type-label text-sm text-white">{kind}</span>
      )}
    </span>
  )
}

/** There is no G-code to draw before the slicer is done. */
export const previewPath = ({ id, status }: Job) =>
  status === 'slicing' || status === 'slice_failed' ? null : `/jobs/${id}/preview`

/** The colour of each filament of a job, by its number in the G-code: that of the spool while it prints from one. */
export function filamentColors(job: Job, state?: PrinterState): string[] {
  const colors: string[] = []
  for (const { paint_index, requested, slot_index } of job.slot_mapping?.entries ?? []) {
    const slot = isPrinting(job) ? state?.filament.slots.find(({ index }) => index === slot_index) : undefined
    colors[paint_index] = slot?.color ?? requested.color ?? '#888888'
  }
  return colors
}

export function JobRow({ job, children }: { job: Job; children?: ReactNode }) {
  return (
    <li>
      <a
        href={href({ page: 'job', id: job.id })}
        className="flex items-center gap-4 p-3 pr-4 -outline-offset-2 transition-colors duration-100 hover:bg-ink/5"
      >
        <Thumbnail path={previewPath(job)} />
        <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-4 gap-y-1 text-base/6 sm:text-sm/5">
          <div className="min-w-0 flex-1 basis-40">
            <p className="type-label line-clamp-2 wrap-anywhere">{job.name}</p>
            {children && <p className="truncate text-soft tabular-nums">{children}</p>}
          </div>
          <Status tone={jobTone[job.status]}>{t.jobStatus[job.status]}</Status>
        </div>
      </a>
    </li>
  )
}

/** Only the printer knows why it paused. */
export const PauseBanner = ({ pause }: { pause: Pick<JobError, 'message' | 'printer_code' | 'help_url'> }) => (
  <Banner tone="warning" title={t.events.kind.print_paused_by_printer}>
    <p>{pause.message}</p>
    <p>{t.panel.pausedText}</p>
    <HelpLink code={pause.printer_code} href={pause.help_url} />
  </Banner>
)

export function JobErrorBanner({ error, title }: { error: JobError; title?: string }) {
  const { text, detail } = explain(error.code, error.message)
  return (
    <Banner tone="danger" title={title ?? text}>
      {title && <p>{text}</p>}
      {/* Without a code, the printer said only that it failed. */}
      {detail && (error.code !== 'printer_failed' || error.printer_code) && <p className="whitespace-pre-line">{detail}</p>}
      <HelpLink code={error.printer_code} href={error.help_url} />
    </Banner>
  )
}

export function PrintControls({ state, job }: { state: PrinterState; job: Job }) {
  const { run, busy } = useAction()
  const [confirming, setConfirming] = useState(false)
  const can = printControls(state, job)
  return (
    <div className="grid grid-cols-[1fr_auto] gap-2">
      {job.status === 'paused' ? (
        <Button
          size="md"
          look="primary"
          icon={PlayIcon}
          disabled={!can.resume || busy}
          onClick={() => run(() => api.resumeJob(job.id))}
        >
          {t.panel.resume}
        </Button>
      ) : (
        <Button
          size="md"
          look="primary"
          icon={PauseIcon}
          disabled={!can.pause || busy}
          onClick={() => run(() => api.pauseJob(job.id))}
        >
          {t.panel.pause}
        </Button>
      )}
      <Button size="md" icon={StopIcon} disabled={!can.cancel || busy} onClick={() => setConfirming(true)}>
        {t.panel.cancel}
      </Button>
      {confirming && (
        <Confirm
          title={t.panel.cancelTitle}
          text={t.panel.cancelText}
          action={t.panel.cancel}
          keep={job.status === 'paused' ? t.panel.keepPaused : t.panel.keep}
          onConfirm={() => run(() => api.cancelJob(job.id))}
          onClose={() => setConfirming(false)}
        />
      )}
    </div>
  )
}

/** The only place of the interface that starts a print. */
export function PrintDialog({ job, onClose }: { job: Job; onClose: () => void }) {
  const { run, busy } = useAction()
  const { data: state } = usePrinter()
  const { data: preferences } = useQuery({ queryKey: keys.preferences, queryFn: api.preferences })
  const [bedClear, setBedClear] = useState(false)
  const [plateInPlace, setPlateInPlace] = useState(false)
  const [leveling, setLeveling] = useState<boolean>()
  const [chosen, setChosen] = useState<Record<number, number>>({})

  const loaded = state?.filament.slots.filter(({ status }) => status === 'loaded') ?? []
  const mapping = (job.slot_mapping?.entries ?? []).map((entry) => {
    const slot = chosen[entry.paint_index] ?? entry.slot_index
    return { ...entry, slot: loaded.some(({ index }) => index === slot) ? slot : null }
  })
  const complete = mapping.every(({ slot }) => slot !== null)
  const settled = job.slot_mapping?.status === 'resolved' && !Object.keys(chosen).length

  const print = () =>
    run(
      () =>
        api.printJob(job.id, {
          ...(job.slice && { slice_id: job.slice.slice_id }),
          ...(!settled &&
            mapping.length > 0 && {
              slot_mapping: mapping.map(({ paint_index, slot }) => ({ paint_index, slot_index: slot! })),
            }),
          ...(leveling !== undefined && { auto_leveling: leveling }),
          confirmation: { bed_clear: bedClear, plate_in_place: plateInPlace, confirmed_via: 'ui_dialog' },
        }),
      { onSuccess: onClose },
    )

  return (
    <Dialog title={t.print.title(job.name)} onClose={onClose}>
      <form
        className="flex flex-col gap-6"
        onSubmit={(event) => {
          event.preventDefault()
          print()
        }}
      >
        {loaded.length === 0 && mapping.length > 0 && <Banner tone="warning">{t.print.noSlot}</Banner>}
        {loaded.length > 0 &&
          mapping.map(({ paint_index, requested, slot }) => (
            <SpoolChoice
              key={paint_index}
              label={
                mapping.length > 1
                  ? t.print.chooseFor(paint_index + 1, requested.material)
                  : t.print.choose(requested.material)
              }
              color={requested.color ?? null}
              slots={loaded}
              value={slot}
              onChange={(index) => setChosen({ ...chosen, [paint_index]: index })}
            />
          ))}
        {loaded.length > 0 && mapping.some(({ requested }) => requested.color) && <Note>{t.print.swatch}</Note>}
        <fieldset className="flex flex-col sm:gap-3 pointer-coarse:gap-0">
          <legend className="type-label mb-1 sm:mb-3 text-base sm:text-sm">{t.print.check}</legend>
          <Checkbox
            name="bed_clear"
            label={t.print.bedClear}
            checked={bedClear}
            onChange={(event) => setBedClear(event.target.checked)}
          />
          <Checkbox
            name="plate_in_place"
            label={t.print.plateInPlace}
            checked={plateInPlace}
            onChange={(event) => setPlateInPlace(event.target.checked)}
          />
        </fieldset>
        <div className="border-t border-line pt-2 sm:pt-5">
          <Checkbox
            name="auto_leveling"
            label={t.print.leveling}
            checked={leveling ?? preferences?.auto_leveling ?? true}
            onChange={(event) => setLeveling(event.target.checked)}
          />
        </div>
        {/* The dialog scrolls when the window is low. */}
        <div className="sticky bottom-0 -mx-6 -mb-6 grid grid-cols-[auto_1fr] gap-2 border-t border-line bg-sheet px-6 pt-4 pb-6">
          <Button size="md" onClick={onClose}>
            {t.common.cancel}
          </Button>
          <Button size="md" look="primary" type="submit" disabled={busy || !bedClear || !plateInPlace || !complete}>
            {t.print.submit}
          </Button>
        </div>
      </form>
    </Dialog>
  )
}

/** The loaded spools. Each shows its color against the one the file asks for, like two paint samples. */
function SpoolChoice({
  label,
  color,
  slots,
  value,
  onChange,
}: {
  label: string
  /** The color the file asks for. */
  color: string | null
  slots: FilamentSlot[]
  value: number | null
  onChange: (index: number) => void
}) {
  const name = useId()
  return (
    <fieldset className="grid gap-2 sm:grid-cols-2">
      <legend className="type-label mb-2 text-base sm:text-sm">{label}</legend>
      {slots.map((slot) => (
        <label
          key={slot.index}
          className="flex min-h-14 cursor-pointer items-center gap-3 rounded-md py-2 pr-3 pl-2 inset-ring inset-ring-line outline-signal transition-colors duration-100 hover:bg-ink/5 has-checked:inset-ring-2 has-checked:inset-ring-signal has-focus-visible:outline-2 has-focus-visible:outline-offset-2"
        >
          <input
            type="radio"
            name={name}
            required
            value={slot.index}
            checked={value === slot.index}
            onChange={() => onChange(slot.index)}
            className="sr-only"
          />
          <span className="relative flex h-10 w-16 shrink-0 overflow-hidden rounded-sm" aria-hidden="true">
            {color && <span className="flex-1" style={{ background: color }} />}
            <span className="flex-1" style={{ background: slot.color ?? 'transparent' }} />
            <span className="absolute inset-0 rounded-sm inset-ring inset-ring-ink/35" />
          </span>
          <span className="min-w-0 text-base/6 sm:text-sm/5">
            <span className="type-label block wrap-anywhere">{slotName(slot)}</span>
            <span className="block text-soft">{t.filament.position(slot.index + 1)}</span>
          </span>
        </label>
      ))}
    </fieldset>
  )
}
