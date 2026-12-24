/** A sliced plate: its picture, or every line of it by layer. */
import { useQuery } from '@tanstack/react-query'
import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react'
import { api } from '../api/client'
import { type Coloring, decodeToolpath, LayerStage, speedColors, speedRange, type Toolpath } from '../editor/layers3d'
import { Slider } from '../editor/tools'
import { format, t } from '../text'
import { Banner, Button, Checkbox, Progress, Segmented } from './ui'

const TRAVEL = 0
const known: Record<string, string> = {
  Travel: '#5f7fa6',
  'Outer wall': '#ff8a3c',
  'Inner wall': '#ffd23f',
  'Overhang wall': '#3f6fff',
  'Sparse infill': '#b03a3a',
  'Internal solid infill': '#9a55d6',
  'Top surface': '#f0484a',
  'Bottom surface': '#6a6fd8',
  Bridge: '#4d8fd1',
  'Internal Bridge': '#6aa7dc',
  'Gap infill': '#d8dee0',
  Skirt: '#2f9e8f',
  Brim: '#2f9e8f',
  Support: '#45b649',
  'Support interface': '#1f7a3a',
  'Support transition': '#1f7a3a',
  'Prime tower': '#a7b99a',
  Ironing: '#ff9db0',
  Custom: '#7fd07f',
}

export function LayerView({
  fileId,
  picture,
  filaments = [],
  initial = false,
}: {
  /** The G-code. */
  fileId: string
  picture: ReactNode
  /** The colour of each filament, by its number in the G-code. */
  filaments?: string[]
  /** Whether the layers show without asking. */
  initial?: boolean
}) {
  const [open, setOpen] = useState(initial)
  const path = useQuery({
    queryKey: ['toolpath', fileId],
    queryFn: () => api.toolpath(fileId).then(decodeToolpath),
    enabled: open,
    staleTime: Number.POSITIVE_INFINITY,
    gcTime: 60_000,
    retry: false,
  })
  const toggle = (
    <Button onClick={() => setOpen(!open)}>{open ? t.layers.hide : t.layers.show}</Button>
  )
  if (open && path.data?.moves) return <Layers path={path.data} filaments={filaments} toggle={toggle} />
  return (
    <div className="flex min-w-0 flex-col gap-3">
      {picture}
      {open && path.isPending && <Progress value={null} label={t.layers.loading} />}
      {path.isError && <Banner tone="warning">{t.layers.failed}</Banner>}
      <div>{toggle}</div>
    </div>
  )
}

function Layers({ path, filaments, toggle }: { path: Toolpath; filaments: string[]; toggle: ReactNode }) {
  const { layers, features, moves } = path
  const [layer, setLayer] = useState(layers.length)
  const [alone, setAlone] = useState(false)
  /** How much of the last layer, or null for all of it. */
  const [lines, setLines] = useState<number | null>(null)
  const [coloring, setColoring] = useState<Coloring>('feature')
  const [hidden, setHidden] = useState<ReadonlySet<number>>(new Set([TRAVEL]))
  const speeds = useMemo(() => speedRange(path), [path])
  const host = useRef<HTMLDivElement>(null)
  const stage = useRef<LayerStage>(null)
  const [failed, setFailed] = useState(false)

  const { start, z } = layers[layer - 1]!
  const inLayer = (layers[layer]?.start ?? moves) - start
  const shown = Math.min(lines ?? inLayer, inLayer)

  useEffect(() => {
    try {
      stage.current = new LayerStage(host.current!, path)
    } catch {
      setFailed(true)
    }
    return () => {
      stage.current?.dispose()
      stage.current = null
    }
  }, [path])
  useEffect(() =>
    stage.current?.update({
      coloring,
      featureColors: features.map((name) => known[name] ?? '#888888'),
      filamentColors: filaments,
      hidden,
      from: alone ? start : 0,
      to: start + shown,
    }),
  )

  return (
    <div className="flex min-w-0 flex-col gap-4">
      <div className="relative isolate h-80 overflow-hidden rounded-lg bg-sheet sm:h-[clamp(20rem,100dvh-24rem,42rem)]">
        <div ref={host} role="img" aria-label={t.job.preview} className="absolute inset-0" />
        {failed && (
          <div className="absolute inset-3">
            <Banner tone="warning">{t.layers.failed}</Banner>
          </div>
        )}
        <div className="absolute bottom-3 left-3">{toggle}</div>
      </div>
      <div className="flex flex-col gap-2">
        <Slider
          label={t.layers.upTo}
          text={t.layers.value(format.number(layer), format.number(layers.length), format.number(z, 2))}
          min={1}
          max={layers.length}
          step={1}
          value={layer}
          onChange={(value) => {
            setLayer(value)
            setLines(null)
          }}
        />
        <Slider
          label={t.layers.step}
          text={`${format.number(shown)} / ${format.number(inLayer)}`}
          min={0}
          max={inLayer}
          step={1}
          value={shown}
          onChange={setLines}
        />
        <Checkbox label={t.layers.alone} checked={alone} onChange={(event) => setAlone(event.target.checked)} />
      </div>
      <Segmented label={t.layers.colorBy} options={t.layers.coloring} value={coloring} onChange={setColoring} />
      {coloring === 'speed' && (
        <div className="flex items-center gap-3 text-base text-soft tabular-nums sm:text-sm">
          <span>{t.layers.speed(format.number(speeds[0] / 60))}</span>
          <span
            className="h-2 flex-1 rounded-full"
            style={{ background: `linear-gradient(to right, ${speedColors.join()})` }}
            aria-hidden="true"
          />
          <span>{t.layers.speed(format.number(speeds[1] / 60))}</span>
        </div>
      )}
      <fieldset className="grid grid-cols-1 gap-x-6 gap-y-2 sm:grid-cols-2 xl:grid-cols-3">
        <legend className="type-label mb-2 text-base sm:text-sm">{t.layers.lineTypes}</legend>
        {features.map((name, index) => (
          <div key={name} className="flex items-center gap-3">
            <div className="min-w-0 flex-1">
              <Checkbox
                label={name}
                checked={!hidden.has(index)}
                onChange={(event) => {
                  const next = new Set(hidden)
                  if (event.target.checked) next.delete(index)
                  else next.add(index)
                  setHidden(next)
                }}
              />
            </div>
            {(coloring === 'feature' || index === TRAVEL) && (
              <span className="h-2 w-6 shrink-0 rounded-full" style={{ backgroundColor: known[name] ?? '#888888' }} aria-hidden="true" />
            )}
          </div>
        ))}
      </fieldset>
    </div>
  )
}
