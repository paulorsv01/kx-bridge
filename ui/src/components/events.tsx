import type { LogEntry } from '../api/types'
import { jobTone, type Tone } from '../domain/printer'
import { t, format } from '../text'
import { href } from '../route'
import { explain, HelpLink } from './errors'
import { List, Status } from './ui'

/** Newest first. `inJob` leaves out what the page around it already says. */
export function EventList({ entries, inJob }: { entries: LogEntry[]; inJob?: boolean }) {
  return (
    <List>
      {entries.toReversed().map((entry) => (
        <EventRow key={entry.event_id} entry={entry} inJob={inJob} />
      ))}
    </List>
  )
}

function EventRow({ entry, inJob }: { entry: LogEntry; inJob?: boolean }) {
  let tone: Tone
  let title: string
  let detail: string | undefined
  if (entry.type === 'print.job') {
    const { status, error } = entry.data
    tone = jobTone[status]
    title = t.jobStatus[status]
    detail = error ? explain(error.code, error.message).text : undefined
  } else {
    const { kind, state, message } = entry.data
    tone = state === 'cleared' ? 'neutral' : 'danger'
    title = state === 'cleared' ? `${t.events.kind[kind]} (${t.events.cleared})` : t.events.kind[kind]
    detail = state === 'cleared' ? undefined : message
  }
  return (
    <li className="flex flex-wrap justify-between gap-x-6 gap-y-1 px-4 py-3 text-base/6 sm:text-sm/5">
      <div className="min-w-48 flex-1">
        <div className="flex flex-wrap items-baseline gap-x-4">
          <p className="type-label">
            <Status tone={tone}>{title}</Status>
          </p>
          {!inJob && entry.type === 'print.job' && (
            <p className="min-w-0 truncate max-sm:pl-4">
              <a
                href={href({ page: 'job', id: entry.data.job_id })}
                className="text-soft underline decoration-ink/25 underline-offset-2 hover:text-ink"
              >
                {entry.data.name}
              </a>
            </p>
          )}
        </div>
        <div className="pl-4 wrap-anywhere text-soft">
          {detail && <p>{detail}</p>}
          {entry.type === 'printer.error' && <HelpLink code={entry.data.printer_code} href={entry.data.help_url} />}
        </div>
      </div>
      <time dateTime={entry.occurred_at} className="shrink-0 text-soft tabular-nums">
        {format.dateTime(entry.occurred_at)}
      </time>
    </li>
  )
}
