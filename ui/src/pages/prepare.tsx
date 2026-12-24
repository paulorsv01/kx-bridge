import { useQuery } from '@tanstack/react-query'
import { api } from '../api/client'
import { useAction } from '../api/hooks'
import { keys } from '../api/live'
import type { StoredFile } from '../api/types'
import { LoadError } from '../components/errors'
import { LayerView } from '../components/layers'
import { EmptyPlate, PartPicture } from '../components/printed'
import { Banner, Button, Facts, Loading, Note } from '../components/ui'
import { Workspace } from '../components/workspace'
import { Editor } from '../editor/editor'
import { go } from '../route'
import { format, t } from '../text'

const KOBRA_X = 'Anycubic Kobra X'

/** From a stored file to a job. Nothing here reaches the printer. */
export function Prepare({ id }: { id: string }) {
  const file = useQuery({ queryKey: [...keys.files, 'one', id], queryFn: () => api.file(id) })
  if (file.isPending || file.isError) {
    return (
      <Workspace stage={<EmptyPlate />}>
        {file.isPending ? <Loading /> : <LoadError error={file.error} onRetry={() => void file.refetch()} />}
      </Workspace>
    )
  }
  if (file.data.metadata.type === 'model') return <Editor source={{ file: id }} name={file.data.filename} />
  return <Sliced file={file.data} />
}

/** The plate of a job, to change and slice again. */
export function EditJob({ id }: { id: string }) {
  const { data: job } = useQuery({ queryKey: keys.job(id), queryFn: () => api.job(id) })
  return <Editor source={{ job: id }} name={job?.name} />
}

function Sliced({ file: { id, filename, metadata, has_thumbnail } }: { file: StoredFile }) {
  const { run, busy } = useAction()
  const sliced = metadata.type === 'gcode' ? metadata : null
  const model = sliced?.printer_model
  const facts: [string, string][] = []
  if (sliced?.estimated_duration_s) facts.push([t.prepare.duration, format.duration(sliced.estimated_duration_s)])
  if (sliced?.total_grams) facts.push([t.prepare.weight, `${format.number(sliced.total_grams, 1)} g`])
  if (sliced?.layer_count && sliced.layer_height_mm) {
    facts.push([
      t.prepare.layers,
      t.prepare.layersOf(format.number(sliced.layer_count), format.number(sliced.layer_height_mm, 2)),
    ])
  }
  return (
    <Workspace
      stage={
        <LayerView
          fileId={id}
          filaments={sliced?.paints.some(({ color }) => color) ? sliced.paints.map(({ color }) => color ?? '') : []}
          fallback={has_thumbnail ? <PartPicture path={`/files/${id}/thumbnail`} /> : <EmptyPlate />}
        />
      }
      foot={
        <div className="grid">
          <Button
            size="md"
            look="primary"
            disabled={busy}
            onClick={() =>
              run(() => api.createJob({ file_id: id, plate: 1 }).then((job) => go({ page: 'job', id: job.id })))
            }
          >
            {t.prepare.gcodeSubmit}
          </Button>
        </div>
      }
    >
      <div className="flex flex-col gap-2">
        <h1 className="type-title wrap-anywhere">{filename}</h1>
        <Note>{t.prepare.gcodeText}</Note>
      </div>
      {model && model !== KOBRA_X && <Banner tone="warning">{t.prepare.otherPrinter(model)}</Banner>}
      {facts.length > 0 && <Facts items={facts} />}
    </Workspace>
  )
}
