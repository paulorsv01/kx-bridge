/** The printer: what stands on its plate, when it is done, and what it is loaded with. */
import { useQuery } from '@tanstack/react-query'
import type { ReactNode } from 'react'
import { api } from '../api/client'
import { usePrinter } from '../api/hooks'
import { keys } from '../api/live'
import type { Job, PrinterState } from '../api/types'
import { LoadError } from '../components/errors'
import { filamentColors, JobRow, PauseBanner, PrintControls, previewPath } from '../components/job'
import { Filaments, Machine } from '../components/machine'
import { Picture } from '../components/picture'
import { EmptyPlate, PartPicture, PrintedPart } from '../components/printed'
import { PrinterStage } from '../components/stage'
import { Banner, Button, ButtonLink, List, Loading, Note, Readout, Section } from '../components/ui'
import { UploadArea } from '../components/upload'
import { Workspace } from '../components/workspace'
import { isPrinting, type LayerProgress } from '../domain/printer'
import { href } from '../route'
import { format, t } from '../text'

export function Panel() {
  const printer = usePrinter()
  if (printer.isPending || printer.isError) {
    return (
      <div className="p-6">
        {printer.isPending ? (
          <Loading />
        ) : (
          <LoadError error={printer.error} onRetry={() => void printer.refetch()} />
        )}
      </div>
    )
  }
  const state = printer.data
  return (
    <UploadArea>
      {(pick, uploading) =>
        state.active_job_id ? (
          <Printing state={state} id={state.active_job_id} />
        ) : (
          <Idle
            state={state}
            choose={(look) => (
              <Button size="md" look={look} disabled={uploading} onClick={pick}>
                {t.panel.chooseFile}
              </Button>
            )}
          />
        )
      }
    </UploadArea>
  )
}

function PartOf({ job, colors, progress }: { job: Job; colors: string[]; progress: LayerProgress | null }) {
  // A G-code that came sliced is the job's own file.
  const fileId = job.slice?.gcode_file_id ?? job.file_id
  const path = previewPath(job)
  const picture = (
    <>
      <EmptyPlate />
      {path && <PartPicture path={path} />}
    </>
  )
  return fileId ? <PrintedPart fileId={fileId} filaments={colors} progress={progress} fallback={picture} /> : picture
}

function Layout({
  state,
  part,
  foot,
  color,
  children,
}: {
  state: PrinterState
  part: ReactNode
  foot?: ReactNode
  color?: string | null
  children: ReactNode
}) {
  return (
    <Workspace
      stage={<PrinterStage state={state}>{part}</PrinterStage>}
      // On a phone the strip would push down when it is done, so it comes last there.
      below={
        <div className="max-md:hidden">
          <Filaments state={state} />
        </div>
      }
      foot={foot}
      color={color}
    >
      {state.link.status === 'offline' && (
        <Banner tone="danger" title={t.link.offlineTitle}>
          {state.link.reason && t.link.reason[state.link.reason]}
        </Banner>
      )}
      {children}
      <Machine state={state} />
      <div className="-mx-4 border-y border-line bg-sheet sm:-mx-6 md:hidden">
        <Filaments state={state} />
      </div>
    </Workspace>
  )
}

const JobLink = ({ job }: { job: Job }) => (
  <a
    href={href({ page: 'job', id: job.id })}
    className="type-label relative self-start text-base/6 wrap-anywhere underline after:absolute after:inset-x-0 after:-inset-y-3 decoration-ink/25 underline-offset-4 hover:decoration-ink"
  >
    {job.name}
  </a>
)

/** Sliced and sent jobs wait for a decision. The others are on their way there. */
function useUnprinted() {
  const { data } = useQuery({ queryKey: [...keys.jobs, 'active'], queryFn: () => api.jobs('active') })
  const jobs = data?.jobs.filter((job) => !isPrinting(job)) ?? []
  const decision = jobs.find(({ status }) => status === 'ready' || status === 'sent')
  return { jobs, decision, title: decision ? t.panel.waiting : t.panel.underway }
}

const Jobs = ({ jobs }: { jobs: Job[] }) => (
  <List>
    {jobs.map((job) => (
      <JobRow key={job.id} job={job}>
        {job.slice?.estimated_duration_s && format.duration(job.slice.estimated_duration_s)}
      </JobRow>
    ))}
  </List>
)

/** Asks for a file where it would go. It has the plate's colour, so the grid stays out of the words. */
const DropHere = () => (
  <div className="pointer-events-none absolute inset-x-0 top-[57%] flex -translate-y-1/2 justify-center pointer-coarse:hidden">
    <p className="type-title rounded-md bg-plate px-4 py-2 text-white">{t.panel.drop}</p>
  </div>
)

/** After a print its part is still on the plate, so it stays in the picture. */
function Idle({ state, choose }: { state: PrinterState; choose: (look: 'primary' | 'soft') => ReactNode }) {
  const { phase } = state.printer
  const ended = phase === 'finished' || phase === 'cancelled' || phase === 'failed' ? phase : null
  const { jobs, decision, title } = useUnprinted()
  const { data: last } = useQuery({
    queryKey: [...keys.jobs, 'ended', 'last'],
    // A job that was discarded or not sliced ended too, but left nothing on the plate.
    queryFn: () => api.jobs('ended').then(({ jobs }) => jobs.find(({ started_at }) => started_at) ?? null),
    enabled: ended !== null,
  })
  const job = ended && last
  const [headline, note] = ended
    ? [t.panel.ended[ended], t.panel.endedText]
    : state.link.status === 'online'
      ? [t.panel.idle, t.panel.idleText]
      : [t.panel.away, t.panel.awayText]
  return (
    <Layout
      state={state}
      part={
        job ? (
          <PartOf
            job={job}
            // What it printed from is still loaded, so it keeps the colour it was printed in.
            colors={filamentColors({ ...job, status: 'printing' }, state)}
            progress={ended === 'finished' ? null : job.progress}
          />
        ) : (
          <>
            <EmptyPlate />
            {!decision && <DropHere />}
          </>
        )
      }
      foot={
        <div className="grid auto-cols-auto grid-flow-col gap-2">
          {decision ? (
            <ButtonLink size="md" look="primary" href={href({ page: 'job', id: decision.id })}>
              {t.panel.check}
            </ButtonLink>
          ) : (
            job?.file_id && (
              <ButtonLink size="md" look="primary" href={href({ page: 'prepare', id: job.file_id })}>
                {t.panel.again}
              </ButtonLink>
            )
          )}
          {choose(decision || job?.file_id ? 'soft' : 'primary')}
        </div>
      }
    >
      {jobs.length > 0 && (
        <>
          <Readout>
            <h1 className="type-display text-balance">{title}</h1>
          </Readout>
          <Jobs jobs={jobs} />
        </>
      )}
      {jobs.length === 0 && (
        <Readout>
          <h1 className="type-display text-balance">{headline}</h1>
          {job && <JobLink job={job} />}
          <Note>{note}</Note>
        </Readout>
      )}
      {jobs.length > 0 && ended && (
        <div className="flex flex-col gap-2">
          <h2 className="type-title">{headline}</h2>
          {job && <JobLink job={job} />}
          <Note>{note}</Note>
        </div>
      )}
      <Recent />
    </Layout>
  )
}

const RECENT = 4

function Recent() {
  // The stream says nothing about files, and this page stays open for days: ask again whenever somebody returns.
  const { data } = useQuery({ queryKey: [...keys.files, 'panel', 'recent'], queryFn: () => api.files(''), staleTime: 0 })
  // The slicer's G-codes are stored too, next to the model they come from.
  const models = data?.files.filter(({ kind }) => kind !== 'gcode').slice(0, RECENT)
  if (!models?.length) return null
  return (
    <Section title={t.panel.recent}>
      <ul role="list" className="grid grid-cols-2 gap-x-3 gap-y-4">
        {models.map((file) => (
          <li key={file.id}>
            <a href={href({ page: 'prepare', id: file.id })} className="group flex flex-col gap-2 rounded-md">
              <span className="aspect-4/3 overflow-hidden rounded-md">
                <Picture path={file.has_thumbnail ? `/files/${file.id}/thumbnail` : null} kind={file.kind} />
              </span>
              <span className="text-base/6 wrap-anywhere underline decoration-transparent underline-offset-4 group-hover:decoration-ink/40 sm:text-sm/5">
                {file.filename}
              </span>
            </a>
          </li>
        ))}
      </ul>
    </Section>
  )
}

const NOTHING_YET: LayerProgress = { fraction: 0, layer: null, total_layers: null }

function Printing({ state, id }: { state: PrinterState; id: string }) {
  const { data: job } = useQuery({ queryKey: keys.job(id), queryFn: () => api.job(id) })
  const { jobs, title } = useUnprinted()
  const { progress, pause, printer } = state
  const step = printer.preparation_step
  const phase =
    printer.phase === 'preparing' && step ? ((t.step as Record<string, string>)[step] ?? step) : t.phase[printer.phase]
  const left = progress?.remaining_s ?? null
  const colors = job ? filamentColors(job, state) : []
  const color = state.filament.slots.find(({ is_active }) => is_active)?.color ?? colors.find(Boolean)
  return (
    <Layout
      state={state}
      part={
        job ? <PartOf job={job} colors={colors} progress={progress ?? NOTHING_YET} /> : <EmptyPlate />
      }
      foot={job && <PrintControls state={state} job={job} />}
      color={color}
    >
      <Readout>
        <div className="flex flex-col gap-3">
          <h1 className="text-balance">
            {left === null || printer.phase !== 'printing' ? (
              <span className="type-display">{phase}</span>
            ) : (
              <DoneAt seconds={left} />
            )}
          </h1>
          {left !== null && <p className="text-base/6 tabular-nums">{t.panel.left(format.duration(left))}</p>}
        </div>
        {progress && <PrintProgress progress={progress} />}
        {job && <JobLink job={job} />}
      </Readout>
      {pause && <PauseBanner pause={pause} />}
      {jobs.length > 0 && (
        <Section title={title}>
          <Jobs jobs={jobs} />
        </Section>
      )}
    </Layout>
  )
}

const HALF_DAY = 12 * 3600

/** With the day once the hour alone could be of two days. */
function DoneAt({ seconds }: { seconds: number }) {
  const end = new Date(Date.now() + seconds * 1000)
  return (
    <>
      <span className="type-title block pb-1">{seconds < HALF_DAY ? t.panel.doneAt : t.panel.doneOn(format.weekday(end))}</span>{' '}
      <span className="type-readout">{format.time(end)}</span>
    </>
  )
}

function PrintProgress({ progress: { fraction, layer, total_layers } }: { progress: LayerProgress }) {
  return (
    <div className="flex flex-col gap-2">
      <div
        role="progressbar"
        aria-label={t.panel.progress}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.floor(fraction * 100)}
        className="h-3 overflow-hidden rounded-full bg-ink/25"
      >
        <div
          className="h-full w-(--progress) min-w-3 rounded-full bg-ink"
          style={{ '--progress': `${fraction * 100}%` } as React.CSSProperties}
        />
      </div>
      <p className="flex justify-between gap-4 text-base/6 tabular-nums sm:text-sm/5">
        <span className="type-label">{format.percent(fraction)}</span>
        {layer !== null && total_layers !== null && (
          <span className="text-soft">{t.panel.layerOf(format.number(layer), format.number(total_layers))}</span>
        )}
      </p>
    </div>
  )
}
