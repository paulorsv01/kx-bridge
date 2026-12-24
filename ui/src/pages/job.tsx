import { PencilSquareIcon } from '@heroicons/react/16/solid'
import { useQuery } from '@tanstack/react-query'
import { type ReactNode, useState } from 'react'
import { api } from '../api/client'
import { useAction, usePrinter } from '../api/hooks'
import { keys } from '../api/live'
import type { Job as JobType, StoredFile } from '../api/types'
import { LoadError } from '../components/errors'
import { EventList } from '../components/events'
import { filamentColors, JobErrorBanner, PauseBanner, PrintControls, PrintDialog, previewPath } from '../components/job'
import { LayerView } from '../components/layers'
import { LastPlate, PartPicture, PrintedPart } from '../components/printed'
import { Spool } from '../components/spool'
import { Banner, Button, ButtonLink, Facts, Loading, Note, Progress, Readout, Status } from '../components/ui'
import { Workspace } from '../components/workspace'
import { isPrinting, jobTone, type LayerProgress } from '../domain/printer'
import { href } from '../route'
import { format, t } from '../text'

const NOTHING: LayerProgress = { fraction: 0, layer: null, total_layers: null }

export function Job({ id }: { id: string }) {
  const query = useQuery({ queryKey: keys.job(id), queryFn: () => api.job(id) })
  const { data: events } = useQuery({ queryKey: keys.jobEvents(id), queryFn: () => api.events({ job_id: id }) })
  const { data: printer } = usePrinter()
  const job = query.data
  const fileId = job?.file_id ?? null
  // A G-code came sliced, so its own numbers count.
  const { data: file } = useQuery({
    queryKey: [...keys.files, 'one', fileId],
    queryFn: () => api.file(fileId!),
    enabled: !!job && !job.slice && fileId !== null,
  })
  if (query.isPending || !job) {
    return <div className="p-6">{query.isError ? <LoadError error={query.error} onRetry={() => void query.refetch()} /> : <Loading />}</div>
  }

  const gcode = file?.metadata.type === 'gcode' ? file : null
  const filaments = filamentColors(job, printer)
  const progress = printer?.active_job_id === job.id ? printer.progress : job.progress
  // How much of it stands on the plate, or null before the print and once all of it does.
  const partial = job.status === 'completed' ? null : (progress ?? (isPrinting(job) ? NOTHING : null))

  return (
    <Workspace
      color={filaments.find(Boolean)}
      stage={<PlateOf job={job} fileId={job.slice?.gcode_file_id ?? gcode?.id ?? null} filaments={filaments} partial={partial} />}
      foot={<Foot job={job} />}
    >
      <Readout>
        <div className="flex flex-col gap-1">
          <h1 className="type-title text-balance wrap-anywhere">{job.name}</h1>
          <p className="text-base/6 sm:text-sm/5">
            <Status tone={jobTone[job.status]}>{job.status === 'ready' ? t.job.ready : t.jobStatus[job.status]}</Status>
          </p>
        </div>
        <Outcome job={job} gcode={gcode} partial={partial} />
      </Readout>
      <Trouble job={job} />
      <Spools job={job} />
      <Rest job={job} gcode={gcode} />
      {!!events?.length && (
        <section className="flex flex-col gap-3">
          <h2 className="type-label text-base sm:text-sm">{t.job.timeline}</h2>
          <EventList entries={events} inJob />
        </section>
      )}
    </Workspace>
  )
}

function PlateOf({
  job,
  fileId,
  filaments,
  partial,
}: {
  job: JobType
  fileId: string | null
  filaments: string[]
  partial: LayerProgress | null
}) {
  const path = previewPath(job)
  const picture = path && <PartPicture path={path} />
  const edit = job.slice && !isPrinting(job) && job.status !== 'sending' && (
    <ButtonLink icon={PencilSquareIcon} href={href({ page: 'edit', id: job.id })}>
      {t.job.edit}
    </ButtonLink>
  )
  if (partial && fileId) {
    return (
      <PrintedPart fileId={fileId} filaments={filaments} progress={partial} fallback={picture}>
        {edit}
      </PrintedPart>
    )
  }
  return (
    <LayerView fileId={fileId} filaments={filaments} fallback={picture}>
      {job.status === 'slicing' && <LastPlate />}
      {edit}
    </LayerView>
  )
}

/** What went wrong, or could. */
function Trouble({ job }: { job: JobType }) {
  const warnings = job.slice?.warnings ?? []
  return (
    <>
      {job.error && (job.status === 'paused' ? <PauseBanner pause={job.error} /> : <JobErrorBanner error={job.error} />)}
      {job.last_error && !job.error && <JobErrorBanner error={job.last_error} title={t.job.lastError} />}
      {job.status === 'lost' && <Banner tone="warning">{t.job.lostText}</Banner>}
      {warnings.length > 0 && (
        <Banner tone="warning" title={t.job.warnings}>
          <ul role="list">
            {warnings.map((warning) => (
              <li key={warning}>{warning}</li>
            ))}
          </ul>
        </Banner>
      )}
    </>
  )
}

const grams = (weight: number) => `${format.number(weight, 1)} g`

const took = ({ started_at, ended_at }: JobType) =>
  started_at && ended_at ? (Date.parse(ended_at) - Date.parse(started_at)) / 1000 : null

const numbersOf = (job: JobType, gcode: StoredFile | null) =>
  job.slice ?? (gcode?.metadata.type === 'gcode' ? gcode.metadata : null)

/** The number that matters now, and what the print takes. */
function Outcome({ job, gcode, partial }: { job: JobType; gcode: StoredFile | null; partial: LayerProgress | null }) {
  const { data: state } = usePrinter()
  const sliced = numbersOf(job, gcode)
  const left = isPrinting(job) && state?.active_job_id === job.id ? state.progress?.remaining_s : null
  const lasted = took(job)

  let main: [string, string] | null = null
  if (left != null) main = [format.duration(left), t.job.left]
  else if (job.status === 'completed' && lasted !== null) main = [format.duration(lasted), t.job.took]
  else if (job.ended_at && partial) main = [format.percent(partial.fraction), job.status === 'lost' ? t.job.lastSeen : t.job.reached]
  else if (sliced?.estimated_duration_s) main = [format.duration(sliced.estimated_duration_s), t.job.duration]

  const rest: [string, string][] = []
  if (partial && !job.ended_at) rest.push([format.percent(partial.fraction), t.job.printed])
  else if (partial && lasted !== null) rest.push([format.duration(lasted), t.job.took])
  else if (sliced?.total_grams) rest.push([grams(sliced.total_grams), t.job.weight])
  if (partial?.layer != null && partial.total_layers) {
    rest.push([t.job.layerOf(format.number(partial.layer), format.number(partial.total_layers)), t.job.layers])
  } else if (sliced?.layer_count && sliced.layer_height_mm) {
    rest.push([format.number(sliced.layer_count), t.job.layersOf(format.number(sliced.layer_height_mm, 2))])
  }
  if (!main && !rest.length) return null
  return (
    <dl className="grid grid-cols-2 gap-x-4 gap-y-5 tabular-nums">
      {main && <Measure value={main[0]} name={main[1]} isMain />}
      {rest.map(([value, name]) => (
        <Measure key={name} value={value} name={name} />
      ))}
    </dl>
  )
}

const Measure = ({ value, name, isMain }: { value: string; name: string; isMain?: boolean }) => (
  <div className={`flex flex-col-reverse justify-end ${isMain ? 'col-span-full gap-1' : ''}`}>
    <dt className="type-caption text-base/6 text-soft sm:text-sm/5">{name}</dt>
    <dd className={isMain ? 'type-readout' : 'type-figure'}>{value}</dd>
  </div>
)

function Spools({ job }: { job: JobType }) {
  const entries = job.slot_mapping?.entries ?? []
  if (!entries.length) return null
  return (
    <ul role="list" aria-label={t.filament.title} className="flex flex-col gap-3">
      {entries.map(({ paint_index, requested, slot_index }) => (
        <li key={paint_index} className="flex items-center gap-3 text-base/6 sm:text-sm/5">
          <Spool color={requested.color ?? null} />
          <div className="min-w-0">
            <p className="type-label wrap-anywhere">{requested.material}</p>
            <p className="text-soft">{slot_index === null ? t.job.unresolved : t.filament.position(slot_index + 1)}</p>
          </div>
        </li>
      ))}
    </ul>
  )
}

/** The facts nobody decides by, and the actions that are not the next step. */
function Rest({ job, gcode }: { job: JobType; gcode: StoredFile | null }) {
  const { run, busy } = useAction()
  const sliced = numbersOf(job, gcode)
  const preset = sliced?.process_preset ?? job.process_preset
  const items: [string, ReactNode][] = []
  if (preset) items.push([t.job.preset, preset.replace(' @Kobra X', '')])
  // While it prints, the progress takes its place among the numbers.
  if (isPrinting(job) && sliced?.total_grams) items.push([t.job.weight, grams(sliced.total_grams)])
  if (job.ended_at) {
    if (job.status === 'completed' && sliced?.estimated_duration_s) {
      items.push([t.job.estimate, format.duration(sliced.estimated_duration_s)])
    }
    items.push([t.job.ended, format.dateTime(job.ended_at)])
  }
  items.push([t.job.origin, t.origin[job.origin]], [t.job.created, format.dateTime(job.created_at)])
  const isWaiting = job.status === 'ready' || job.status === 'sent'
  return (
    <>
      <Facts items={items} />
      {isWaiting && (
        <div className="flex justify-between gap-2">
          {job.status === 'ready' && (
            <Button disabled={busy} onClick={() => run(() => api.sendJob(job.id))}>
              {t.job.send}
            </Button>
          )}
          <Button look="ghost" disabled={busy} onClick={() => run(() => api.discardJob(job.id))}>
            {t.job.discard}
          </Button>
        </div>
      )}
    </>
  )
}

function Waiting({ label, text }: { label: string; text: string }) {
  return (
    <div role="status" className="flex flex-col gap-3">
      <Progress value={null} label={label} />
      <Note>{text}</Note>
    </div>
  )
}

/** The next step. */
function Foot({ job }: { job: JobType }) {
  const { run, busy } = useAction()
  const { data: state } = usePrinter()
  const [printing, setPrinting] = useState(false)

  if (job.status === 'slicing') {
    return (
      <div className="grid gap-4">
        <Waiting label={t.jobStatus.slicing} text={t.job.slicingText} />
        <Button size="md" disabled={busy} onClick={() => run(() => api.discardJob(job.id))}>
          {t.job.stopSlicing}
        </Button>
      </div>
    )
  }
  if (job.status === 'sending') return <Waiting label={t.jobStatus.sending} text={t.job.sendingText} />
  if (job.status === 'ready' || job.status === 'sent') {
    return (
      <div className="grid gap-3">
        {job.status === 'sent' && <Note>{t.job.sentText}</Note>}
        <Button size="md" look="primary" onClick={() => setPrinting(true)}>
          {t.job.print}
        </Button>
        {printing && <PrintDialog job={job} onClose={() => setPrinting(false)} />}
      </div>
    )
  }
  if (job.status === 'starting') return <Waiting label={t.jobStatus.starting} text={t.job.startingText} />
  if (isPrinting(job)) return state && <PrintControls state={state} job={job} />
  if (!job.file_id) return null
  const isBroken = job.status === 'slice_failed'
  return (
    <div className="grid">
      <ButtonLink
        size="md"
        look="primary"
        href={href(isBroken ? { page: 'edit', id: job.id } : { page: 'prepare', id: job.file_id })}
      >
        {isBroken ? t.job.edit : t.job.again}
      </ButtonLink>
    </div>
  )
}
