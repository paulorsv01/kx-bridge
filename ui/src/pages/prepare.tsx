import { useQuery } from '@tanstack/react-query'
import { useId, useState } from 'react'
import { api } from '../api/client'
import { useAction, usePrinter } from '../api/hooks'
import { keys } from '../api/live'
import type { JobCreate, PresetCatalog } from '../api/types'
import { LoadError } from '../components/errors'
import { Part } from '../components/part'
import { SpoolPicker } from '../components/spool'
import { Bench, Stage } from '../components/stage'
import { Banner, Button, Field, Input, Loading, Note } from '../components/ui'
import { go } from '../route'
import { format, t } from '../text'

const KOBRA_X = 'Anycubic Kobra X'

/** From a stored file to a job. Nothing here reaches the printer. */
export function Prepare({ id }: { id: string }) {
  const { run, busy } = useAction()
  const file = useQuery({ queryKey: [...keys.files, 'one', id], queryFn: () => api.file(id) })
  const { data: presets } = useQuery({ queryKey: keys.presets, queryFn: api.presets })
  const { data: preferences } = useQuery({ queryKey: keys.preferences, queryFn: api.preferences })
  const { data: printer } = usePrinter()
  const [preset, setPreset] = useState<string>()
  const [plate, setPlate] = useState('1')
  const [slotIndex, setSlotIndex] = useState<number>()

  if (file.isPending) return <Loading />
  if (file.isError) return <LoadError error={file.error} onRetry={() => void file.refetch()} />
  const { metadata, filename, kind, has_thumbnail } = file.data
  const loaded = printer?.filament.slots.filter(({ status }) => status === 'loaded') ?? []
  const slot = loaded.find(({ index }) => index === slotIndex) ?? loaded.find(({ is_active }) => is_active) ?? loaded[0]
  const isModel = metadata.type === 'model'

  const create = () => {
    const request: JobCreate = { file_id: id, plate: 1 }
    if (isModel) {
      request.plate = Number(plate)
      request.process_preset = preset ?? preferences!.default_process_preset
      request.materials = [
        {
          material: slot!.material_family ?? slot!.material ?? '',
          color: slot!.color,
          slot_index: slot!.index,
        },
      ]
    }
    run(() => api.createJob(request).then((job) => go({ page: 'job', id: job.id })))
  }

  return (
    <Bench
      stage={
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
    >
      <h1 className="type-title wrap-anywhere">{filename}</h1>
      <form
        className="flex flex-col gap-7"
        onSubmit={(event) => {
          event.preventDefault()
          create()
        }}
      >
        {isModel ? (
          <>
            {presets && (
              <Quality
                presets={presets.process}
                value={preset ?? preferences?.default_process_preset ?? null}
                onChange={setPreset}
              />
            )}
            {metadata.plates > 1 && (
              <Field label={t.prepare.plate}>
                {(id) => (
                  <Input
                    id={id}
                    name="plate"
                    type="number"
                    inputMode="numeric"
                    required
                    min={1}
                    max={metadata.plates}
                    value={plate}
                    onChange={(event) => setPlate(event.target.value)}
                  />
                )}
              </Field>
            )}
            {slot ? (
              <SpoolPicker label={t.prepare.filament} slots={loaded} value={slot.index} onChange={setSlotIndex} />
            ) : (
              printer && <Banner tone="warning">{t.prepare.noFilament}</Banner>
            )}
          </>
        ) : (
          <>
            <Note>{t.prepare.gcodeText}</Note>
            {metadata.printer_model && metadata.printer_model !== KOBRA_X && (
              <Banner tone="warning">{t.prepare.otherPrinter(metadata.printer_model)}</Banner>
            )}
          </>
        )}
        <div>
          <Button size="md" look="primary" type="submit" disabled={busy || (isModel && (!slot || !preferences))}>
            {isModel ? t.prepare.submit : t.prepare.gcodeSubmit}
          </Button>
        </div>
      </form>
    </Bench>
  )
}

/** The presets, each with its layers drawn to scale. */
function Quality({
  presets,
  value,
  onChange,
}: {
  presets: PresetCatalog['process']
  value: string | null
  onChange: (id: string) => void
}) {
  const name = useId()
  return (
    <fieldset>
      <legend className="type-label mb-2 text-base sm:text-sm">{t.prepare.preset}</legend>
      <div className="flex flex-col gap-px overflow-hidden rounded-md bg-line inset-ring inset-ring-line">
        {presets.map(({ id, layer_height_mm }) => (
          <label
            key={id}
            className="flex min-h-12 cursor-pointer items-center gap-3 bg-sheet px-3 text-base transition-colors duration-100 hover:bg-ink/5 has-checked:bg-ink has-checked:text-ground has-focus-visible:outline-2 has-focus-visible:-outline-offset-4 has-focus-visible:outline-live sm:min-h-10 sm:text-sm"
          >
            <input
              type="radio"
              name={name}
              value={id}
              checked={value === id}
              onChange={() => onChange(id)}
              className="sr-only"
            />
            <span
              className="h-6 w-5 shrink-0 bg-[repeating-linear-gradient(to_top,currentColor_0_calc(var(--layer)-1px),transparent_calc(var(--layer)-1px)_var(--layer))] opacity-70"
              style={{ '--layer': `${layer_height_mm * 25}px` } as React.CSSProperties}
              aria-hidden="true"
            />
            <span className="type-label min-w-0 flex-1 truncate">
              {id.replace(' @Kobra X', '').replace(/ [\d.]+$/, '')}
            </span>
            <span className="shrink-0 tabular-nums">{t.prepare.layer(format.number(layer_height_mm, 2))}</span>
          </label>
        ))}
      </div>
    </fieldset>
  )
}
