import { useQuery } from '@tanstack/react-query'
import type { ReactNode } from 'react'
import { api } from '../api/client'
import { usePrinter } from '../api/hooks'
import { keys } from '../api/live'
import type { Job, PrinterState } from '../api/types'
import { HelpLink, LoadError } from '../components/errors'
import { JobRow, PrintControls, previewPath } from '../components/job'
import { Filaments, Machine } from '../components/machine'
import { Part } from '../components/part'
import { Bench, LiveStage, Ruler } from '../components/stage'
import { Banner, Button, List, Loading, Note, Section } from '../components/ui'
import { UploadArea } from '../components/upload'
import { builtFraction, isPrinting } from '../domain/printer'
import { href } from '../route'
import { format, t } from '../text'

export function Panel() {
  const printer = usePrinter()
  const jobs = useQuery({ queryKey: [...keys.jobs, 'active'], queryFn: () => api.jobs('active') })
  if (printer.isPending) return <Loading />
  if (printer.isError) return <LoadError error={printer.error} onRetry={() => void printer.refetch()} />
  const state = printer.data
  const waiting = jobs.data?.jobs.filter((job) => !isPrinting(job)) ?? []
  return (
    <UploadArea>
      {(pick, uploading) => (
        <>
          {state.link.status === 'offline' && (
            <Banner tone="danger" title={t.link.offlineTitle}>
              {state.link.reason && t.link.reason[state.link.reason]}
            </Banner>
          )}
          {state.active_job_id ? (
            <Printing state={state} id={state.active_job_id} />
          ) : (
            <Idle state={state}>
              <div>
                <Button size="md" look="primary" disabled={uploading} onClick={pick}>
                  {t.panel.chooseFile}
                </Button>
              </div>
            </Idle>
          )}
          {waiting.length > 0 && (
            <Section title={t.panel.waiting}>
              <List>
                {waiting.map((job) => (
                  <JobRow key={job.id} job={job}>
                    {job.slice?.estimated_duration_s && format.duration(job.slice.estimated_duration_s)}
                  </JobRow>
                ))}
              </List>
            </Section>
          )}
          <Filaments state={state} />
        </>
      )}
    </UploadArea>
  )
}

function Heading({ title, children }: { title: string; children?: ReactNode }) {
  return (
    <div className="flex flex-col gap-2">
      <h1 className="type-display text-balance">{title}</h1>
      {children}
    </div>
  )
}

/** After a print its part is still on the plate, so it stays in the picture. */
function Idle({ state, children }: { state: PrinterState; children: ReactNode }) {
  const { phase } = state.printer
  const ended = phase === 'finished' || phase === 'cancelled' || phase === 'failed' ? phase : null
  const { data: last } = useQuery({
    queryKey: [...keys.jobs, 'ended', 'last'],
    queryFn: () => api.jobs('ended').then(({ jobs }) => jobs[0] ?? null),
    enabled: ended !== null,
  })
  const job = ended && last
  const path = job && previewPath(job)
  return (
    <Bench
      stage={
        <LiveStage state={state}>
          {path ? (
            <Part path={path} fraction={ended === 'finished' || !job.progress ? 1 : builtFraction(job.progress)} />
          ) : (
            <p className="type-title text-center text-balance">{t.panel.drop}</p>
          )}
        </LiveStage>
      }
    >
      <Heading title={ended ? t.panel.ended[ended] : t.panel.idle}>
        {job && <JobLink job={job} />}
        {ended && <Note>{t.panel.endedText}</Note>}
      </Heading>
      {children}
      <Machine state={state} />
    </Bench>
  )
}

const JobLink = ({ job }: { job: Job }) => (
  <p className="type-label text-base wrap-anywhere">
    <a
      href={href({ page: 'job', id: job.id })}
      className="underline decoration-ink/25 underline-offset-4 hover:decoration-ink"
    >
      {job.name}
    </a>
  </p>
)

function Printing({ state, id }: { state: PrinterState; id: string }) {
  const { data: job } = useQuery({ queryKey: keys.job(id), queryFn: () => api.job(id) })
  const { progress, pause, printer } = state
  const step = printer.preparation_step
  const phase =
    printer.phase === 'preparing' && step ? ((t.step as Record<string, string>)[step] ?? step) : t.phase[printer.phase]
  const left = progress?.remaining_s ?? null
  const time = [
    left !== null && t.panel.left(format.duration(left)),
    progress?.elapsed_s != null && t.panel.elapsed(format.duration(progress.elapsed_s)),
  ].filter(Boolean)
  const done = progress && [
    format.percent(progress.fraction),
    progress.layer !== null &&
      progress.total_layers !== null &&
      t.panel.layerOf(format.number(progress.layer), format.number(progress.total_layers)),
  ].filter(Boolean)
  const path = job && previewPath(job)
  return (
    <Bench
      stage={
        <LiveStage
          state={state}
          ruler={progress && <Ruler progress={progress} />}
        >
          {path && <Part path={path} fraction={progress ? builtFraction(progress) : 0} build />}
        </LiveStage>
      }
    >
      <Heading title={left === null || printer.phase !== 'printing' ? phase : t.panel.doneAt(format.time(new Date(Date.now() + left * 1000)))}>
        {time.length > 0 && <p className="text-base tabular-nums">{time.join(', ')}</p>}
        {done && <p className="text-base tabular-nums">{done.join(', ')}</p>}
        {job && <JobLink job={job} />}
      </Heading>
      {pause && (
        <Banner tone="warning" title={t.events.kind.print_paused_by_printer}>
          <p>{pause.message}</p>
          <HelpLink code={pause.printer_code} href={pause.help_url} />
        </Banner>
      )}
      {job && <PrintControls state={state} job={job} />}
      <Machine state={state} />
    </Bench>
  )
}
