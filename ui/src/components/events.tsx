import {
  CheckCircleIcon,
  ExclamationTriangleIcon,
  MinusCircleIcon,
  QuestionMarkCircleIcon,
  StopCircleIcon,
} from '@heroicons/react/16/solid'
import { useQuery } from '@tanstack/react-query'
import { api } from '../api/client'
import { keys } from '../api/live'
import type { JobStatus, LogEntry, PrinterErrorEvent, PrintJobEvent } from '../api/types'
import { jobTone } from '../domain/printer'
import { href } from '../route'
import { format, t } from '../text'
import { explain, HelpLink } from './errors'
import type { Icon } from './ui'

const MONTH_MS = String(30 * 24 * 60 * 60 * 1000)

/** The log of the last month, oldest first. */
export const useEvents = (enabled = true) =>
  useQuery({ queryKey: keys.events, queryFn: () => api.events({ max_age_ms: MONTH_MS }), enabled })

const endings: Partial<Record<JobStatus, Icon>> = {
  completed: CheckCircleIcon,
  cancelled: StopCircleIcon,
  discarded: MinusCircleIcon,
  lost: QuestionMarkCircleIcon,
  failed: ExclamationTriangleIcon,
  slice_failed: ExclamationTriangleIcon,
}

const fills = { success: 'fill-done', danger: 'fill-fault', warning: 'fill-heat', info: 'fill-ink', neutral: 'fill-soft' }

/** How a print ended, in a word and a shape. */
export function Result({ status }: { status: JobStatus }) {
  const Glyph = endings[status]
  return (
    <span className="type-label inline-flex items-center gap-1.5 whitespace-nowrap">
      {Glyph && <Glyph className={`size-4 shrink-0 ${fills[jobTone[status]]}`} aria-hidden="true" />}
      {t.jobStatus[status]}
    </span>
  )
}

/** One print from start to end, or an error outside of any print. */
type Happening = {
  id: string
  /** Its last change. */
  at: string
  job: PrintJobEvent | null
  steps: { id: string; at: string; status: JobStatus }[]
  errors: PrinterErrorEvent[]
}

export function gather(entries: LogEntry[]): Happening[] {
  const all = new Map<string, Happening>()
  for (const { event_id, occurred_at: at, type, data } of entries) {
    const id = data.job_id ?? (data as PrinterErrorEvent).error_id
    const known = all.get(id) ?? { id, at, job: null, steps: [], errors: [] }
    if (type === 'print.job') {
      all.set(id, { ...known, at, job: data, steps: [...known.steps, { id: event_id, at, status: data.status }] })
    } else {
      // The event that clears an error repeats all of it.
      all.set(id, { ...known, at, errors: [...known.errors.filter(({ error_id }) => error_id !== data.error_id), data] })
    }
  }
  return [...all.values()]
}

/** What happened to the prints in `entries`. `inJob` leaves out what the page around it already says. */
export function EventList({ entries, inJob }: { entries: LogEntry[]; inJob?: boolean }) {
  return gather(entries).map((happening) => <HappeningView key={happening.id} {...happening} inJob={inJob} />)
}

export function HappeningView({ job, steps, errors, inJob }: Happening & { inJob?: boolean }) {
  // Any other failed print has a printer error of its own (docs/jobs.md section 7).
  const failure = !inJob && (job?.status === 'slice_failed' || job?.status === 'lost') ? job.error : null
  // An error that still stands is at the top of the job's page.
  const told = inJob ? errors.filter(({ cleared_at }) => cleared_at) : errors
  return (
    <div className="flex flex-col gap-3 text-base/6 sm:text-sm/5">
      {job && !inJob && (
        <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-1">
          <a
            href={href({ page: 'job', id: job.job_id })}
            className="type-label min-w-0 underline decoration-ink/25 underline-offset-4 wrap-anywhere hover:decoration-ink max-sm:py-2"
          >
            {job.name}
          </a>
          <Result status={job.status} />
        </div>
      )}
      {failure && <Trouble title={explain(failure.code, failure.message).text} />}
      {told.map((error) => (
        <Trouble
          key={error.error_id}
          title={t.events.kind[error.kind]}
          // Without a code, the printer said only that it failed.
          text={error.kind === 'print_failed' && !error.printer_code ? undefined : error.message}
          at={error.raised_at}
          solvedAt={error.cleared_at}
        >
          <HelpLink code={error.printer_code} href={error.help_url} />
        </Trouble>
      ))}
      {steps.length > 0 && (
        <ol className={inJob ? 'grid gap-1' : 'flex flex-wrap gap-x-5 gap-y-1'}>
          {steps.map(({ id, at, status }) => (
            <li key={id} className="whitespace-nowrap">
              <time dateTime={at} className="text-soft tabular-nums">
                {format.time(at)}
              </time>{' '}
              {t.jobStatus[status]}
            </li>
          ))}
        </ol>
      )}
    </div>
  )
}

function Trouble({
  title,
  text,
  at,
  solvedAt,
  children,
}: {
  title: string
  text?: string
  at?: string
  solvedAt?: string | null
  children?: React.ReactNode
}) {
  return (
    <div className="flex gap-2">
      <span className="flex h-lh items-center">
        <ExclamationTriangleIcon className={`size-4 shrink-0 ${solvedAt ? 'fill-soft' : 'fill-fault'}`} aria-hidden="true" />
      </span>
      <div className="min-w-0 wrap-anywhere">
        <p className="flex flex-wrap gap-x-3">
          <span className="type-label">{title}</span>
          {at && (
            <span className="text-soft tabular-nums">
              {solvedAt ? t.events.solved(format.time(at), format.time(solvedAt)) : format.time(at)}
            </span>
          )}
        </p>
        {text && text !== title && <p>{text}</p>}
        {children}
      </div>
    </div>
  )
}
