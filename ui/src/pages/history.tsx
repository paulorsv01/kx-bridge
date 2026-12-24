import { useInfiniteQuery } from '@tanstack/react-query'
import { type ReactNode, useState } from 'react'
import { api } from '../api/client'
import { keys } from '../api/live'
import type { Job } from '../api/types'
import { explain, LoadError } from '../components/errors'
import { gather, HappeningView, Result, useEvents } from '../components/events'
import { byDay, Group } from '../components/group'
import { previewPath } from '../components/job'
import { Picture } from '../components/picture'
import { Button, ButtonLink, Empty, List, Loading, Page, Segmented } from '../components/ui'
import { href } from '../route'
import { format, t } from '../text'

/** Two views of the past: each print, or everything as it happened. */
function Views({ current, children }: { current: 'history' | 'events'; children: ReactNode }) {
  const link = (page: 'history' | 'events', text: string) => (
    <ButtonLink look={current === page ? 'on' : 'ghost'} aria-current={current === page && 'page'} href={href({ page })}>
      {text}
    </ButtonLink>
  )
  return (
    <Page
      title={t.history.title}
      action={
        <nav aria-label={t.history.title} className="flex rounded-md bg-ink/8 p-0.5">
          {link('history', t.history.prints)}
          {link('events', t.history.log)}
        </nav>
      }
    >
      {children}
    </Page>
  )
}

const endedAt = (job: Job) => job.ended_at ?? job.created_at

export function History() {
  const jobs = useInfiniteQuery({
    queryKey: [...keys.jobs, 'ended'],
    queryFn: ({ pageParam }) => api.jobs('ended', pageParam),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (page) => page.next_page_token ?? undefined,
  })
  const shown = jobs.data?.pages.flatMap((page) => page.jobs)
  return (
    <Views current="history">
      {jobs.isPending && <Loading />}
      {jobs.isError && <LoadError error={jobs.error} onRetry={() => void jobs.refetch()} />}
      {shown?.length === 0 && <Empty title={t.history.none} text={t.history.noneText} />}
      {byDay(shown ?? [], endedAt).map(([day, prints]) => (
        <Group key={day} title={day}>
          <List>
            {prints.map((job) => (
              <Print key={job.id} job={job} />
            ))}
          </List>
        </Group>
      ))}
      {jobs.hasNextPage && (
        <div>
          <Button disabled={jobs.isFetchingNextPage} onClick={() => void jobs.fetchNextPage()}>
            {t.common.more}
          </Button>
        </div>
      )}
    </Views>
  )
}

function Print({ job }: { job: Job }) {
  const { started_at, ended_at, error, slice } = job
  const took = started_at && ended_at && format.duration((Date.parse(ended_at) - Date.parse(started_at)) / 1000)
  const filaments = slice?.paints.filter(({ used }) => used) ?? []
  return (
    <li>
      <a
        href={href({ page: 'job', id: job.id })}
        className="grid grid-cols-[5rem_minmax(0,1fr)] items-center gap-x-4 p-3 text-base/6 -outline-offset-2 transition-colors duration-100 hover:bg-ink/5 sm:grid-cols-[5rem_minmax(0,1fr)_9rem_8.5rem] sm:pr-4 sm:text-sm/5"
      >
        <span className="aspect-square overflow-hidden rounded-md max-sm:self-start">
          <Picture path={previewPath(job)} kind={slice ? 'gcode' : 'model_stl'} />
        </span>
        <div className="flex min-w-0 flex-col gap-x-4 gap-y-1 sm:contents">
          <div className="min-w-0">
            <p className="type-label wrap-anywhere">{job.name}</p>
            <p className="text-soft tabular-nums">{t.history.from(format.time(endedAt(job)), t.history.origin[job.origin])}</p>
            {error && <p className="text-pretty text-fault">{explain(error.code, error.message).text}</p>}
          </div>
          <div className="flex flex-wrap gap-x-4 tabular-nums max-sm:order-1 sm:flex-col">
            {took && <p>{t.history.took(took)}</p>}
            {slice?.total_grams && (
              <p className="flex items-center gap-1.5 text-soft">
                {filaments.map(({ paint_index, color }) => color && (
                  <span
                    key={paint_index}
                    style={{ background: color }}
                    className="size-3 shrink-0 rounded-full inset-ring inset-ring-ink/35"
                    aria-hidden="true"
                  />
                ))}
                {t.history.used(format.number(slice.total_grams, 1), filaments[0]?.material ?? '')}
              </p>
            )}
          </div>
          <Result status={job.status} />
        </div>
      </a>
    </li>
  )
}

export function Events() {
  const [filter, setFilter] = useState<'all' | 'errors'>('all')
  const events = useEvents()
  const shown =
    events.data &&
    gather(events.data).filter(
      ({ job, errors }) => filter === 'all' || errors.length || job?.error,
    )
  return (
    <Views current="events">
      <div className="sm:w-56">
        <Segmented
          label={t.events.filter}
          options={{ all: t.events.all, errors: t.events.errors }}
          value={filter}
          onChange={setFilter}
        />
      </div>
      {events.isPending && <Loading />}
      {events.isError && <LoadError error={events.error} onRetry={() => void events.refetch()} />}
      {shown?.length === 0 && <Empty title={t.events.none} text={t.events.noneText} />}
      {byDay(shown ?? [], ({ at }) => at).map(([day, happenings]) => (
        <Group key={day} title={day}>
          <List>
            {happenings.map((happening) => (
              <li key={happening.id} className="p-4">
                <HappeningView {...happening} steps={filter === 'errors' ? [] : happening.steps} />
              </li>
            ))}
          </List>
        </Group>
      ))}
    </Views>
  )
}
