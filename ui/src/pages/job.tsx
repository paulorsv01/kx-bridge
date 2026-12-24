import { PaperAirplaneIcon } from '@heroicons/react/16/solid'
import { useQuery } from '@tanstack/react-query'
import { type ReactNode, useState } from 'react'
import { api } from '../api/client'
import { useAction, usePrinter } from '../api/hooks'
import { keys } from '../api/live'
import type { Job as JobType } from '../api/types'
import { LoadError } from '../components/errors'
import { EventList } from '../components/events'
import { JobErrorBanner, PrintControls, PrintDialog, previewPath } from '../components/job'
import { LayerView } from '../components/layers'
import { Part } from '../components/part'
import { Spool } from '../components/spool'
import { Bench, Ruler, Stage } from '../components/stage'
import { Banner, Button, ButtonLink, Facts, Loading, Note, Progress, Section } from '../components/ui'
import { builtFraction, isPrinting } from '../domain/printer'
import { href } from '../route'
import { format, t } from '../text'

export function Job({ id }: { id: string }) {
  const query = useQuery({ queryKey: keys.job(id), queryFn: () => api.job(id) })
  const { data: events } = useQuery({ queryKey: keys.jobEvents(id), queryFn: () => api.events({ job_id: id }) })
  if (query.isPending) return <Loading />
  if (query.isError) return <LoadError error={query.error} onRetry={() => void query.refetch()} />
  const job = query.data
  const path = previewPath(job)
  const { progress } = job
  const partial = progress && job.status !== 'completed' ? progress : null
  const isWaiting = job.status === 'ready' || job.status === 'sent'
  const picture = (
    <Stage ruler={partial && <Ruler progress={partial} />}>
      {path && <Part path={path} fraction={partial ? builtFraction(partial) : 1} build />}
    </Stage>
  )
  const filaments: string[] = []
  for (const { paint_index, requested } of job.slot_mapping?.entries ?? []) {
    filaments[paint_index] = requested.color ?? '#888888'
  }
  return (
    <>
      <Bench
        stage={
          // While it prints, the picture shows how far it is.
          job.slice && !partial ? (
            <LayerView fileId={job.slice.gcode_file_id} picture={picture} filaments={filaments} initial={isWaiting} />
          ) : (
            picture
          )
        }
      >
        <div className="flex flex-col gap-2">
          <h1 className="type-display text-balance">
            {job.status === 'ready' ? t.job.ready : t.jobStatus[job.status]}
          </h1>
          <p className="type-label text-base wrap-anywhere">{job.name}</p>
          <Note>{t.job.from(t.origin[job.origin], format.dateTime(job.created_at))}</Note>
        </div>
        {job.error && <JobErrorBanner error={job.error} />}
        {job.last_error && !job.error && <JobErrorBanner error={job.last_error} title={t.job.lastError} />}
        {job.status === 'lost' && <Banner tone="warning">{t.job.lostText}</Banner>}
        <Actions job={job} />
        <Result job={job} />
      </Bench>
      {!!events?.length && (
        <Section title={t.job.timeline}>
          <EventList entries={events} inJob />
        </Section>
      )}
    </>
  )
}

function Waiting({ label, text }: { label: string; text?: string }) {
  return (
    <div role="status" className="flex flex-col gap-3">
      <Progress value={null} label={label} />
      {text && <Note>{text}</Note>}
    </div>
  )
}

function Actions({ job }: { job: JobType }) {
  const { run, busy } = useAction()
  const { data: state } = usePrinter()
  const [printing, setPrinting] = useState(false)
  const discard = (label: string) => (
    <Button size="md" look="ghost" disabled={busy} onClick={() => run(() => api.discardJob(job.id))}>
      {label}
    </Button>
  )
  const row = (children: ReactNode) => <div className="flex flex-wrap gap-2">{children}</div>

  if (job.status === 'slicing') {
    return (
      <>
        <Waiting label={t.jobStatus.slicing} text={t.job.slicingText} />
        {row(discard(t.job.stopSlicing))}
      </>
    )
  }
  if (job.status === 'sending') return <Waiting label={t.jobStatus.sending} />
  if (job.status === 'ready' || job.status === 'sent') {
    return (
      <>
        {job.status === 'sent' && <Note>{t.job.sentText}</Note>}
        {row(
          <>
            <Button size="md" look="primary" onClick={() => setPrinting(true)}>
              {t.job.print}
            </Button>
            {job.status === 'ready' && (
              <Button size="md" icon={PaperAirplaneIcon} disabled={busy} onClick={() => run(() => api.sendJob(job.id))}>
                {t.job.send}
              </Button>
            )}
            {job.slice && <EditLink job={job} />}
            {discard(t.job.discard)}
          </>,
        )}
        {printing && <PrintDialog job={job} onClose={() => setPrinting(false)} />}
      </>
    )
  }
  if (isPrinting(job)) {
    return (
      <>
        {job.status === 'starting' && <Waiting label={t.jobStatus.starting} text={t.job.startingText} />}
        {state && <PrintControls state={state} job={job} />}
      </>
    )
  }
  if (!job.file_id) return null
  return row(
    <>
      <ButtonLink size="md" look="primary" href={href({ page: 'prepare', id: job.file_id })}>
        {t.job.again}
      </ButtonLink>
      {(job.slice || job.status === 'slice_failed') && <EditLink job={job} />}
    </>,
  )
}

const EditLink = ({ job }: { job: JobType }) => (
  <ButtonLink size="md" href={href({ page: 'edit', id: job.id })}>
    {t.job.edit}
  </ButtonLink>
)

function Result({ job }: { job: JobType }) {
  const { slice, slot_mapping, file_id } = job
  // A G-code came sliced, so its own numbers count.
  const { data: file } = useQuery({
    queryKey: [...keys.files, 'one', file_id],
    queryFn: () => api.file(file_id!),
    enabled: !slice && !!file_id,
  })
  const sliced = slice ?? (file?.metadata.type === 'gcode' ? file.metadata : null)
  const items: [string, ReactNode][] = []
  if (sliced?.estimated_duration_s) items.push([t.job.duration, format.duration(sliced.estimated_duration_s)])
  if (sliced?.total_grams) items.push([t.job.weight, `${format.number(sliced.total_grams, 1)} g`])
  if (sliced?.layer_count && sliced.layer_height_mm) {
    const { layer_count, layer_height_mm } = sliced
    items.push([t.job.layers, t.job.layerValue(format.number(layer_count), format.number(layer_height_mm, 2))])
  }
  const preset = sliced?.process_preset ?? job.process_preset
  if (preset) items.push([t.job.preset, preset.replace(' @Kobra X', '')])
  if (job.started_at && job.ended_at) {
    items.push([t.job.took, format.duration((Date.parse(job.ended_at) - Date.parse(job.started_at)) / 1000)])
  }
  if (job.ended_at) items.push([t.job.ended, format.dateTime(job.ended_at)])
  const spools = slot_mapping?.entries ?? []
  return (
    <>
      {spools.length > 0 && (
        <ul role="list" aria-label={t.filament.title} className="flex flex-col gap-3">
          {spools.map(({ paint_index, requested, slot_index }) => (
            <li key={paint_index} className="flex items-center gap-3 text-base/6 sm:text-sm/5">
              <Spool color={requested.color ?? null} />
              <div>
                <p className="type-label">{requested.material}</p>
                <p className="text-soft">
                  {slot_index === null ? t.job.unresolved : t.filament.position(slot_index + 1)}
                </p>
              </div>
            </li>
          ))}
        </ul>
      )}
      {items.length > 0 && <Facts items={items} />}
      {!!slice?.warnings.length && (
        <Banner tone="warning" title={t.job.warnings}>
          <ul role="list">
            {slice.warnings.map((warning) => (
              <li key={warning}>{warning}</li>
            ))}
          </ul>
        </Banner>
      )}
    </>
  )
}
