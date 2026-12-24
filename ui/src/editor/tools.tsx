/** The tools at the edge of the plate, and what the chosen one offers. */
import type { ComponentProps, ReactNode } from 'react'
import { Euler, MathUtils, Matrix4, Quaternion, Vector3 } from 'three'
import { Button, Checkbox, Note, Segmented } from '../components/ui'
import { t } from '../text'
import { Swatch } from './filaments'
import { DraftInput } from './form'
import type { Layer } from './mesh'
import { fromMatrix4, type Material, type Meshes, objectBox, type PlateObject, toMatrix4, turned } from './plate'
import { type Brush, isPaint, marks, type Selection, type Tool } from './viewport'

const drawings: Record<Tool, ReactNode> = {
  move: <path d="M8 1v14M1 8h14M8 1 5.8 3.2M8 1l2.2 2.2M8 15l-2.2-2.2M8 15l2.2-2.2M1 8l2.2-2.2M1 8l2.2 2.2M15 8l-2.2-2.2M15 8l-2.2 2.2" />,
  rotate: <path d="M13.5 8A5.5 5.5 0 1 1 11.6 3.8M12 1v3.2H8.8" />,
  scale: <path d="M2 9v5h5M2 14l5.5-5.5M9 2h5v5M14 2 8.5 7.5" />,
  flat: <path d="M1.5 14.5h13M4 11.5 8 4l5 2.7-2.6 4.8ZM8 1v.1" />,
  supports: <path d="M2 2h12v4H2ZM4 6v8M8 6v8M12 6v8M2 14.5h12" />,
  seam: <path d="M8 1v14M5 3 3 5v6l2 2M11 3l2 2v6l-2 2" strokeDasharray="none" />,
  color: <path d="M13 2.5 7.5 9 6 7.8 11.5 1.5ZM6 8.5c-2 0-3 1.5-3 3S2 14 1.5 14c3 1 6 0 6-3" />,
}
export const tools = Object.keys(drawings) as Tool[]

/** As in OrcaSlicer. */
export const shortcuts: Record<Tool, string> = {
  move: 'M',
  rotate: 'R',
  scale: 'S',
  flat: 'F',
  supports: 'L',
  seam: 'P',
  color: 'N',
}

const beside = 'max-md:bottom-full max-md:mb-2 md:top-1/2 md:left-full md:ml-2 md:-translate-y-1/2'
const sides = {
  right: `${beside} max-md:left-0`,
  /** Near the end of the row that the tools are on a phone. */
  rightEnd: `${beside} max-md:right-0`,
  below: 'top-full right-0 mt-2',
  /** On a phone these buttons are at the top. */
  above: 'max-md:top-full max-md:left-0 max-md:mt-2 md:right-0 md:bottom-full md:mb-2',
}

/** An icon over the plate. Its name and its key show on hover and on focus. */
export function StageButton({
  label,
  keys,
  tip,
  children,
  ...props
}: { label: string; keys?: string; tip: keyof typeof sides | null } & Omit<ComponentProps<'button'>, 'className'>) {
  return (
    <button
      type="button"
      {...props}
      aria-label={label}
      className="group/tip relative flex h-12 min-w-0 items-center justify-center rounded-md text-soft transition-colors duration-100 enabled:hover:bg-ink/8 enabled:hover:text-ink disabled:text-soft/45 aria-pressed:bg-signal aria-pressed:text-on-signal aria-pressed:hover:bg-signal aria-pressed:hover:text-on-signal max-md:w-12 md:size-(--tool)"
    >
      {children}
      {tip && (
        <span
          className={`type-label pointer-events-none invisible absolute z-2 flex items-center gap-2 rounded-md bg-ink px-2.5 py-1.5 text-sm whitespace-nowrap text-ground group-hover/tip:visible group-focus-visible/tip:visible ${sides[tip]}`}
          aria-hidden="true"
        >
          {label}
          {keys && <kbd className="font-sans font-normal text-ground/75">{keys}</kbd>}
        </span>
      )}
    </button>
  )
}

/** Buttons over the plate that belong together. */
export const StageGroup = ({ children, ...props }: Omit<ComponentProps<'div'>, 'className'>) => (
  <div {...props} className="pointer-events-auto flex rounded-lg bg-sheet p-1 inset-ring inset-ring-line">
    {children}
  </div>
)

export function ToolBar({
  tool,
  hasPanel,
  onChange,
}: {
  tool: Tool
  /** The panel already says the name. */
  hasPanel: boolean
  onChange: (tool: Tool) => void
}) {
  return (
    <div
      role="toolbar"
      aria-label={t.editor.tools}
      className="pointer-events-auto flex rounded-lg bg-sheet p-1 inset-ring inset-ring-line max-md:w-full max-md:justify-between md:flex-col md:[@media(max-height:30rem)]:grid md:[@media(max-height:30rem)]:grid-cols-2"
    >
      {tools.map((option) => (
        <StageButton
          key={option}
          tip={hasPanel && option === tool ? null : isPaint(option) ? 'rightEnd' : 'right'}
          label={t.editor.tool[option]}
          keys={shortcuts[option]}
          aria-pressed={tool === option}
          onClick={() => onChange(option)}
        >
          <svg viewBox="0 0 16 16" className="size-5 fill-none stroke-current stroke-[1.4]" strokeLinejoin="round" strokeLinecap="round" aria-hidden="true">
            {drawings[option]}
          </svg>
        </StageButton>
      ))}
    </div>
  )
}

const axes = ['X', 'Y', 'Z'] as const
const unit = (axis: number) => new Vector3().setComponent(axis, 1)
const round = (value: number) => `${Math.round(value * 100) / 100}`
const parseNumber = (text: string) => {
  const value = Number(text.trim().replace(',', '.'))
  return text.trim() !== '' && Number.isFinite(value) ? `${value}` : null
}
const parsePositive = (text: string) => {
  const value = parseNumber(text)
  return value !== null && +value > 0 && +value < 1e4 ? value : null
}

interface PanelProps {
  tool: Tool
  /** The only one that is selected. */
  object: PlateObject | null
  selection: Selection
  materials: Material[]
  meshes: Meshes
  brush: Brush
  uniform: boolean
  onUniform: (uniform: boolean) => void
  onBrush: (brush: Partial<Brush>) => void
  /** In plate coordinates, around the middle of what is selected. */
  onTurn: (change: Matrix4) => void
  onMove: (change: Matrix4) => void
  onScale: (factors: Vector3) => void
  onCenter: () => void
  onBestSide: () => void
  onClear: (layer: Layer) => void
}

/** What the chosen tool offers for what is selected. No component, since the page makes no room for nothing. */
export function toolPanel(props: PanelProps): ReactNode {
  const { tool, object, selection } = props
  if (!isPaint(tool) && tool !== 'flat' && !object) {
    const count = selection.objects.length
    const hint = tool === 'scale' && count ? t.editor.scaleOne : tool !== 'move' && !count ? t.editor.pick[tool] : null
    return hint && (
      <p className="bg-sheet px-4 py-3 text-base sm:text-sm md:rounded-lg md:px-3 md:py-2.5 md:inset-ring md:inset-ring-line">{hint}</p>
    )
  }
  return (
    <section
      aria-label={t.editor.tool[tool]}
      className={`flex flex-col gap-3 bg-sheet max-md:p-4 md:rounded-lg md:p-3 md:inset-ring md:inset-ring-line md:w-72`}
    >
      <h2 className="type-label text-base sm:text-sm">{t.editor.tool[tool]}</h2>
      {isPaint(tool) ? (
        <PaintPanel {...props} layer={tool} />
      ) : tool === 'flat' ? (
        <>
          <Note>{t.editor.flatHint}</Note>
          <BestSide {...props} />
        </>
      ) : (
        <TransformPanel {...props} object={object!} />
      )}
    </section>
  )
}

const BestSide = ({ onBestSide }: PanelProps) => <Button onClick={onBestSide}>{t.editor.bestSide}</Button>

const Row = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className="grid grid-cols-[3.5rem_1fr_1fr] items-center gap-2 text-base sm:text-sm">
    <span className="text-soft">{label}</span>
    {children}
  </div>
)

function TransformPanel(props: PanelProps & { object: PlateObject }) {
  const { tool, object, meshes, uniform } = props
  if (tool === 'move') {
    const center = objectBox(object, meshes).getCenter(new Vector3())
    return (
      <>
        <div className="grid grid-cols-2 gap-2">
          {([0, 1] as const).map((axis) => (
            <DraftInput
              key={axis}
              aria-label={axes[axis]}
              value={round(center.getComponent(axis))}
              suffix={`${axes[axis]} mm`}
              parse={parseNumber}
              onCommit={(value) =>
                props.onMove(new Matrix4().makeTranslation(unit(axis).multiplyScalar(+value - center.getComponent(axis))))
              }
            />
          ))}
        </div>
        <Button onClick={props.onCenter}>{t.editor.center}</Button>
      </>
    )
  }
  const rotation = turned(object.matrix)
  if (tool === 'rotate') {
    const angles = new Euler().setFromQuaternion(rotation, 'ZYX')
    const values = [angles.x, angles.y, angles.z]
    return (
      <>
        {axes.map((axis, index) => (
          <div key={axis} className="grid grid-cols-[1fr_auto_auto] gap-2">
            <DraftInput
              aria-label={axis}
              value={round(MathUtils.radToDeg(values[index]!))}
              suffix={`${axis}  °`}
              parse={parseNumber}
              onCommit={(value) => {
                const next = [...values]
                next[index] = MathUtils.degToRad(+value)
                const target = new Quaternion().setFromEuler(new Euler(next[0], next[1], next[2], 'ZYX'))
                props.onTurn(new Matrix4().makeRotationFromQuaternion(target.multiply(rotation.clone().invert())))
              }}
            />
            {[-90, 90].map((degrees) => (
              <Button
                key={degrees}
                aria-label={t.editor.turnBy(axis, degrees)}
                onClick={() => props.onTurn(new Matrix4().makeRotationAxis(unit(index), MathUtils.degToRad(degrees)))}
              >
                {degrees > 0 ? '+90°' : '−90°'}
              </Button>
            ))}
          </div>
        ))}
        <div className="flex flex-wrap gap-2">
          <BestSide {...props} />
          <Button onClick={() => props.onTurn(new Matrix4().makeRotationFromQuaternion(rotation.clone().invert()))}>
            {t.editor.asModeled}
          </Button>
        </div>
      </>
    )
  }
  // Its size along its own axes, however it is turned.
  const straight = new Matrix4().makeRotationFromQuaternion(rotation.clone().invert()).multiply(toMatrix4(object.matrix))
  const size = objectBox({ ...object, matrix: fromMatrix4(straight) }, meshes).getSize(new Vector3())
  const scale = new Vector3()
  toMatrix4(object.matrix).decompose(new Vector3(), new Quaternion(), scale)
  const by = (axis: number, factor: number) =>
    props.onScale(uniform ? new Vector3(factor, factor, factor) : new Vector3(1, 1, 1).setComponent(axis, factor))
  return (
    <>
      {[t.editor.width, t.editor.depth, t.editor.height].map((label, axis) => {
        const [mm, percent] = [size.getComponent(axis), Math.abs(scale.getComponent(axis)) * 100]
        return (
          <Row key={label} label={label}>
            <DraftInput
              aria-label={label}
              value={round(mm)}
              suffix="mm"
              parse={parsePositive}
              onCommit={(value) => by(axis, +value / mm)}
            />
            <DraftInput
              aria-label={t.editor.percent(label)}
              value={round(percent)}
              suffix="%"
              parse={parsePositive}
              onCommit={(value) => by(axis, +value / percent)}
            />
          </Row>
        )
      })}
      <Checkbox label={t.editor.uniform} checked={uniform} onChange={(event) => props.onUniform(event.target.checked)} />
      <Row label={t.editor.mirror}>
        <div className="col-span-2 flex gap-2">
          {axes.map((axis, index) => (
            <Button
              key={axis}
              aria-label={t.editor.mirrorAxis(axis)}
              onClick={() => props.onScale(new Vector3(1, 1, 1).setComponent(index, -1))}
            >
              {axis}
            </Button>
          ))}
        </div>
      </Row>
    </>
  )
}

function PaintPanel({ layer, brush, materials, onBrush, onClear }: PanelProps & { layer: Layer }) {
  const [erase, ...labels] = t.editor.marks[layer]
  const options: [number, string][] =
    layer === 'color'
      ? materials.map((material, index) => [index + 1, t.editor.filament(index + 1, material.material)])
      : labels.map((label, index) => [index + 1, label])
  return (
    <>
      <div role="group" aria-label={t.editor.mark} className="flex flex-wrap gap-1.5">
        {[...options, [0, erase!] as [number, string]].map(([value, label]) => (
          <Button
            key={value}
            look={brush.value === value ? 'on' : 'soft'}
            aria-pressed={brush.value === value}
            onClick={() => onBrush({ value })}
          >
            {layer === 'color' && value > 0 ? (
              <>
                <Swatch color={materials[value - 1]!.color} />
                <span className="sr-only">{label}</span>
                <span aria-hidden="true">{value}</span>
              </>
            ) : (
              <>
                {value > 0 && <Swatch color={`#${(value === 1 ? marks.support : marks.blocked).getHexString()}`} small />}
                {label}
              </>
            )}
          </Button>
        ))}
      </div>
      <Segmented
        label={t.editor.brush}
        options={t.editor.brushes}
        value={brush.shape}
        onChange={(shape) => onBrush({ shape })}
      />
      {brush.shape === 'sphere' && (
        <Slider label={t.editor.size} suffix="mm" min={0.5} max={20} step={0.5} value={brush.radius} onChange={(radius) => onBrush({ radius })} />
      )}
      {brush.shape === 'area' && (
        <Slider label={t.editor.angle} suffix="°" min={1} max={90} step={1} value={brush.angle} onChange={(angle) => onBrush({ angle })} />
      )}
      {layer === 'supports' && <Note>{t.editor.paintHint}</Note>}
      <div className="pointer-coarse:hidden">
        <Note>{t.editor.eraseHint}</Note>
      </div>
      <div>
        <Button look="ghost" onClick={() => onClear(layer)}>
          {t.editor.clear}
        </Button>
      </div>
    </>
  )
}

function Slider({
  label,
  text,
  suffix = '',
  value,
  onChange,
  ...range
}: {
  label: string
  /** What the value means, when the number alone does not say it. */
  text?: string
  suffix?: string
  value: number
  min: number
  max: number
  step: number
  onChange: (value: number) => void
}) {
  return (
    <label className="flex items-center gap-3 text-base sm:text-sm">
      <span className="shrink-0">{label}</span>
      <input
        {...range}
        type="range"
        value={value}
        aria-valuetext={text}
        onChange={(event) => onChange(Number(event.target.value))}
        className="h-10 min-w-0 flex-1 accent-signal sm:h-6"
      />
      <span className="shrink-0 text-soft tabular-nums">{text ?? `${value} ${suffix}`}</span>
    </label>
  )
}
