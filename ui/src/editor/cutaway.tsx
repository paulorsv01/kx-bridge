/** A part cut open: what the settings most people change do to it. */
import { t } from '../text'

const LINE = 1.5
const [LEFT, RIGHT, ARM, TOP, UNDER, FLOOR] = [68, 104, 172, 5, 21, 47]

/** The part's outline, `by` further in: a block with an arm that hangs over the plate. */
const outline = (by: number) =>
  `M${LEFT + by} ${TOP + by}H${ARM - by}V${UNDER - by}H${RIGHT - by}V${FLOOR - by}H${LEFT + by}Z`

export function Cutaway({ walls, infill, support, brim }: { walls: number; infill: number; support: boolean; brim: boolean }) {
  // More walls than this fill the arm.
  const shown = Math.min(Math.max(Math.round(walls) || 0, 0), 6)
  const inside = shown * LINE
  const gap = (LINE * 0.8) / Math.min(infill / 100, 1)
  const lines = infill > 0 ? Array.from({ length: Math.ceil(170 / gap) }, (_, index) => LEFT - 44 + index * gap) : []
  return (
    <svg viewBox="0 0 240 52" role="img" aria-label={t.editor.cutaway} className="w-full rounded-md bg-sheet stroke-ink">
      <clipPath id="cutaway">
        <path d={outline(inside)} />
      </clipPath>
      <path d={lines.map((x) => `M${x} ${FLOOR}l44 -44`).join('')} clipPath="url(#cutaway)" className="stroke-ink/55" strokeWidth={LINE * 0.6} />
      {Array.from({ length: shown }, (_, index) => (
        <path key={index} d={outline(LINE * (index + 0.5))} fill="none" strokeWidth={LINE * 0.62} />
      ))}
      {support && (
        <path
          d={`M${RIGHT + 5} ${UNDER + 2.5}H${ARM - 1}${Array.from({ length: 9 }, (_, index) => `M${RIGHT + 5.5 + index * 7.2} ${UNDER + 2.5}V${FLOOR - 1}`).join('')}`}
          className="stroke-signal"
          strokeWidth="1.2"
        />
      )}
      {brim && <path d={`M${LEFT - 16} ${FLOOR - 1}H${LEFT - 1}M${RIGHT + 1} ${FLOOR - 1}h${support ? 3 : 15}`} strokeWidth="2" />}
      <path d={`M0 ${FLOOR + 0.75}H240`} className="stroke-ink/30" strokeWidth="1.5" />
    </svg>
  )
}
