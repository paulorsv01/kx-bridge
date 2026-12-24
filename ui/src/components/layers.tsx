/** A sliced plate, and what it takes to look into it: layer by layer, line by line. */
import { AdjustmentsHorizontalIcon, XMarkIcon } from '@heroicons/react/16/solid'
import { type ReactNode, useId, useMemo, useRef, useState } from 'react'
import { type Coloring, speedColors, speedRange, type Toolpath } from '../editor/layers3d'
import { format, t } from '../text'
import { Plate, type PlateHandle, PlateLoading, ShowAll, useToolpath } from './printed'
import { Banner, Button, Checkbox, Segmented } from './ui'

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
const colorOf = (feature: string) => known[feature] ?? '#888888'

/** Fills the stage. An empty plate until there is a G-code. */
export function LayerView({
  fileId,
  filaments = [],
  fallback,
  children,
}: {
  /** The G-code. */
  fileId: string | null
  /** The colour of each filament, by its number in the G-code. */
  filaments?: string[]
  /** Shows when the lines are gone, or without WebGL to draw them. */
  fallback?: ReactNode
  /** More buttons over the plate. */
  children?: ReactNode
}) {
  const { data: path, isLoading, isError } = useToolpath(fileId)
  const [hasWebgl, setHasWebgl] = useState(true)
  /** Null is the last one. */
  const [chosen, setLayer] = useState<number | null>(null)
  /** How much of that layer, or null for all of it. */
  const [lines, setLines] = useState<number | null>(null)
  const [alone, setAlone] = useState(false)
  const [picked, setColoring] = useState<Coloring | null>(null)
  const [hidden, setHidden] = useState<ReadonlySet<number>>(new Set([TRAVEL]))
  const [open, setOpen] = useState(false)
  const plate = useRef<PlateHandle>(null)
  const panel = useId()

  const coloring = picked ?? (filaments.length ? 'filament' : 'feature')
  const count = path?.layers.length ?? 0
  const layer = chosen ?? count
  const start = path?.layers[layer - 1]?.start ?? 0
  const inLayer = (path?.layers[layer]?.start ?? path?.moves ?? 0) - start
  const shown = Math.min(lines ?? inLayer, inLayer)
  const isLost = !hasWebgl || isError || path?.moves === 0
  const isReady = path && !isLost

  return (
    <>
      {isLost ? (
        fallback
      ) : (
        <Plate
          ref={plate}
          path={path}
          onFail={() => setHasWebgl(false)}
          view={
            path && {
              coloring,
              featureColors: path.features.map(colorOf),
              filamentColors: filaments,
              hidden,
              from: alone ? start : 0,
              to: start + shown,
            }
          }
        />
      )}
      {isLoading && <PlateLoading />}
      <div
        className={`pointer-events-none absolute inset-y-0 left-0 z-1 flex flex-col items-start gap-2 p-3 *:pointer-events-auto sm:p-4 ${isReady ? 'right-22 bottom-14 max-sm:pr-0' : 'right-0'}`}
        onKeyDown={(event) => event.key === 'Escape' && setOpen(false)}
      >
        <div className="flex gap-2">
          {children}
          {isReady && (
            <>
              <Button
                icon={open ? XMarkIcon : AdjustmentsHorizontalIcon}
                aria-expanded={open}
                aria-controls={panel}
                onClick={() => setOpen(!open)}
              >
                {t.layers.options}
              </Button>
              <ShowAll plate={plate} />
            </>
          )}
        </div>
        {fileId && isLost && (
          <div className="rounded-r-md bg-sheet">
            <Banner tone="warning">{hasWebgl ? t.layers.failed : t.layers.noWebgl}</Banner>
          </div>
        )}
        {isReady && open && (
          <div
            id={panel}
            className="flex min-h-0 w-72 max-w-full flex-col gap-5 overflow-y-auto overscroll-contain rounded-lg bg-sheet p-3 inset-ring sm:p-4 inset-ring-line"
          >
            <Options
              path={path}
              coloring={coloring}
              onColoring={setColoring}
              hidden={hidden}
              onHidden={setHidden}
              alone={alone}
              onAlone={setAlone}
            />
          </div>
        )}
      </div>
      {isReady && (
        <>
          <Fader
            isVertical
            label={t.layers.upTo}
            text={t.layers.value(format.number(layer), format.number(count), format.number(path.layers[layer - 1]!.z, 2))}
            min={1}
            max={count}
            value={layer}
            onChange={(value) => {
              setLayer(value)
              setLines(null)
            }}
          >
            <span className="type-label">{format.number(layer)}</span>
            <span className="text-soft">{t.layers.height(format.number(path.layers[layer - 1]!.z, 2))}</span>
          </Fader>
          <Fader
            label={t.layers.step}
            text={t.layers.stepValue(format.number(shown), format.number(inLayer))}
            min={0}
            max={inLayer}
            value={shown}
            onChange={setLines}
          >
            <span>{t.layers.line(format.number(shown))}</span>
          </Fader>
        </>
      )}
    </>
  )
}

function Options({
  path,
  coloring,
  onColoring,
  hidden,
  onHidden,
  alone,
  onAlone,
}: {
  path: Toolpath
  coloring: Coloring
  onColoring: (coloring: Coloring) => void
  hidden: ReadonlySet<number>
  onHidden: (hidden: ReadonlySet<number>) => void
  alone: boolean
  onAlone: (alone: boolean) => void
}) {
  const speeds = useMemo(() => speedRange(path), [path])
  return (
    <>
      <div className="flex flex-col gap-3">
        <Segmented label={t.layers.colorBy} options={t.layers.coloring} value={coloring} onChange={onColoring} />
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
      </div>
      <Checkbox label={t.layers.alone} checked={alone} onChange={(event) => onAlone(event.target.checked)} />
      <fieldset className="flex flex-col gap-2 border-t border-line pt-4">
        <legend className="sr-only">{t.layers.lineTypes}</legend>
        {path.features.map((name, index) => (
          <div key={name} className="flex items-center gap-3">
            <div className="min-w-0 flex-1">
              <Checkbox
                label={name}
                checked={!hidden.has(index)}
                onChange={(event) => {
                  const next = new Set(hidden)
                  if (event.target.checked) next.delete(index)
                  else next.add(index)
                  onHidden(next)
                }}
              />
            </div>
            {(coloring === 'feature' || index === TRAVEL) && (
              <span
                className="h-2 w-6 shrink-0 rounded-full inset-ring inset-ring-ink/25"
                style={{ backgroundColor: colorOf(name) }}
                aria-hidden="true"
              />
            )}
          </div>
        ))}
      </fieldset>
    </>
  )
}

/** A slider along an edge of the stage. Its handle says where it is. The native input lies on top, unseen. */
function Fader({
  label,
  text,
  isVertical = false,
  value,
  min,
  max,
  onChange,
  children,
}: {
  label: string
  text: string
  isVertical?: boolean
  value: number
  min: number
  max: number
  onChange: (value: number) => void
  /** What the handle shows. */
  children: ReactNode
}) {
  // The handle never leaves the track, so its middle runs over a little less than all of it.
  const at = max > min ? (value - min) / (max - min) : 1
  const style = { '--at': at } as React.CSSProperties
  return isVertical ? (
    <div style={style} className="absolute inset-y-3 right-3 z-1 w-20 sm:inset-y-4 sm:right-4 sm:w-18">
      <Track className="inset-y-0 left-1/2 w-2 -translate-x-1/2">
        <div className="absolute inset-x-0 bottom-0 h-[calc(1.5rem+var(--at)*(100%-3rem))] bg-filament" />
      </Track>
      <input
        type="range"
        aria-label={label}
        aria-valuetext={text}
        min={min}
        max={max}
        value={value}
        onChange={(event) => onChange(Number(event.target.value))}
        className="peer absolute inset-0 size-full cursor-grab touch-none appearance-none opacity-0 [direction:rtl] [writing-mode:vertical-lr] active:cursor-grabbing [&::-moz-range-thumb]:h-12 [&::-moz-range-thumb]:w-20 [&::-webkit-slider-thumb]:h-12 [&::-webkit-slider-thumb]:w-20 [&::-webkit-slider-thumb]:appearance-none"
      />
      <Handle className="inset-x-0 bottom-[calc(var(--at)*(100%-3rem))] h-12 flex-col">{children}</Handle>
    </div>
  ) : (
    <div style={style} className="absolute bottom-3 left-3 right-26 z-1 h-12 sm:bottom-4 sm:left-4 sm:right-28 sm:h-8">
      <Track className="inset-x-0 top-1/2 h-2 -translate-y-1/2">
        <div className="absolute inset-y-0 left-0 w-[calc(3.5rem+var(--at)*(100%-7rem))] bg-filament" />
      </Track>
      <input
        type="range"
        aria-label={label}
        aria-valuetext={text}
        min={min}
        max={max}
        value={value}
        onChange={(event) => onChange(Number(event.target.value))}
        className="peer absolute inset-0 size-full cursor-grab touch-none appearance-none opacity-0 active:cursor-grabbing [&::-moz-range-thumb]:h-12 [&::-moz-range-thumb]:w-28 [&::-webkit-slider-thumb]:h-12 [&::-webkit-slider-thumb]:w-28 [&::-webkit-slider-thumb]:appearance-none"
      />
      <Handle className="inset-y-0 left-[calc(var(--at)*(100%-7rem))] w-28">{children}</Handle>
    </div>
  )
}

const Track = ({ className, children }: { className: string; children: ReactNode }) => (
  <div className={`absolute overflow-hidden rounded-full bg-sheet ${className}`} aria-hidden="true">
    {children}
    <div className="absolute inset-0 rounded-full inset-ring inset-ring-ink/35" />
  </div>
)

const Handle = ({ className, children }: { className: string; children: ReactNode }) => (
  <div
    aria-hidden="true"
    className={`pointer-events-none absolute flex items-center justify-center rounded-md bg-sheet text-base/5 tabular-nums inset-ring inset-ring-ink/35 outline-signal peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:ring-2 peer-focus-visible:ring-white sm:text-sm/4.5 ${className}`}
  >
    {children}
  </div>
)
