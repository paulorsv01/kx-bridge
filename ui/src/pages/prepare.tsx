import { useQuery } from '@tanstack/react-query'
import { api } from '../api/client'
import { useAction } from '../api/hooks'
import { keys } from '../api/live'
import type { StoredFile } from '../api/types'
import { LoadError } from '../components/errors'
import { LayerView } from '../components/layers'
import { Part } from '../components/part'
import { Bench, Stage } from '../components/stage'
import { Banner, Button, Loading, Note } from '../components/ui'
import { Editor } from '../editor/editor'
import { go } from '../route'
import { t } from '../text'

const KOBRA_X = 'Anycubic Kobra X'

/** From a stored file to a job. Nothing here reaches the printer. */
export function Prepare({ id }: { id: string }) {
  const file = useQuery({ queryKey: [...keys.files, 'one', id], queryFn: () => api.file(id) })
  if (file.isPending) return <Loading />
  if (file.isError) return <LoadError error={file.error} onRetry={() => void file.refetch()} />
  if (file.data.metadata.type === 'model') return <Editor source={{ file: id }} name={file.data.filename} />
  return <Sliced file={file.data} />
}

/** The plate of a job, to change and slice again. */
export function EditJob({ id }: { id: string }) {
  const { data: job } = useQuery({ queryKey: keys.job(id), queryFn: () => api.job(id) })
  return <Editor source={{ job: id }} name={job?.name} />
}

function Sliced({ file: { id, filename, metadata, has_thumbnail, kind } }: { file: StoredFile }) {
  const { run, busy } = useAction()
  const model = metadata.type === 'gcode' ? metadata.printer_model : null
  return (
    <Bench
      stage={
        <LayerView
          fileId={id}
          picture={
            <Stage>
              {has_thumbnail ? (
                <Part path={`/files/${id}/thumbnail`} build />
              ) : (
                <div className="flex flex-col items-center gap-2 text-center">
                  <p className="type-display">{t.files.kind[kind]}</p>
                  <p className="text-base text-pretty text-ink/75 sm:text-sm">{t.prepare.noPicture}</p>
                </div>
              )}
            </Stage>
          }
        />
      }
    >
      <h1 className="type-title wrap-anywhere">{filename}</h1>
      <Note>{t.prepare.gcodeText}</Note>
      {model && model !== KOBRA_X && <Banner tone="warning">{t.prepare.otherPrinter(model)}</Banner>}
      <div>
        <Button
          size="md"
          look="primary"
          disabled={busy}
          onClick={() => run(() => api.createJob({ file_id: id, plate: 1 }).then((job) => go({ page: 'job', id: job.id })))}
        >
          {t.prepare.gcodeSubmit}
        </Button>
      </div>
    </Bench>
  )
}
