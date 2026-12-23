import { useInfiniteQuery, useQuery } from '@tanstack/react-query'
import { type ReactNode, useState } from 'react'
import { api } from '../api/client'
import { keys } from '../api/live'
import { LoadError } from '../components/errors'
import { EventList } from '../components/events'
import { JobRow } from '../components/job'
import { Button, ButtonLink, Empty, List, Loading, Page, Segmented } from '../components/ui'
import { href } from '../route'
import { format, t } from '../text'

/** Two views of the past: each print, or everything as it happened. */
function Views({ current, children }: { current: 'history' | 'events'; children: ReactNode }) {
  const link = (page: 'history' | 'events', text: string) => (
    <ButtonLink look={current === page ? 'primary' : 'ghost'} aria-current={current === page && 'page'} href={href({ page })}>
      {text}
    </ButtonLink>
  )
  return (
    <Page
      title={t.history.title}
      action={
        <nav aria-label={t.history.title} className="flex gap-1">
          {link('history', t.history.prints)}
          {link('events', t.history.log)}
        </nav>
      }
    >
      {children}
    </Page>
  )
}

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
      {!!shown?.length && (
        <List>
          {shown.map((job) => (
            <JobRow key={job.id} job={job}>
              {[
                format.dateTime(job.ended_at ?? job.created_at),
                job.started_at &&
                  job.ended_at &&
                  format.duration((Date.parse(job.ended_at) - Date.parse(job.started_at)) / 1000),
                job.slice?.total_grams && `${format.number(job.slice.total_grams, 1)} g`,
              ]
                .filter(Boolean)
                .join(', ')}
            </JobRow>
          ))}
        </List>
      )}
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

const MONTH_MS = String(30 * 24 * 60 * 60 * 1000)

export function Events() {
  const [filter, setFilter] = useState<'all' | 'print.job' | 'printer.error'>('all')
  const events = useQuery({ queryKey: keys.events, queryFn: () => api.events({ max_age_ms: MONTH_MS }) })
  const shown = events.data?.filter(({ type }) => filter === 'all' || type === filter)
  return (
    <Views current="events">
      <div className="flex">
        <Segmented
          label={t.events.filter}
          options={{ all: t.events.all, 'print.job': t.events.prints, 'printer.error': t.events.errors }}
          value={filter}
          onChange={setFilter}
        />
      </div>
      {events.isPending && <Loading />}
      {events.isError && <LoadError error={events.error} onRetry={() => void events.refetch()} />}
      {shown?.length === 0 && <Empty title={t.events.none} text={t.events.noneText} />}
      {!!shown?.length && <EventList entries={shown} />}
    </Views>
  )
}
