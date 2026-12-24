/** Filament, shown as the spool that sits on the printer. */
import { useId } from 'react'
import type { FilamentSlot } from '../api/types'
import { t } from '../text'

/** From the side, the way it hangs on its rod. The winding gets thinner as the filament goes. */
export function Spool({ color, left = null }: { color: string | null; left?: number | null }) {
  const turns = useId()
  const height = 12 + 26 * Math.min(Math.max((left ?? 100) / 100, 0), 1)
  const winding = { x: 9, y: 24 - height / 2, width: 38, height }
  return (
    <svg viewBox="0 0 56 48" className="h-12 w-14 shrink-0" aria-hidden="true">
      {color === null ? (
        <rect x="4.75" y="3.75" width="46.5" height="40.5" rx="3" className="fill-none stroke-soft" strokeWidth="1.5" strokeDasharray="4 4" />
      ) : (
        <>
          <pattern id={turns} width="4" height="4" patternUnits="userSpaceOnUse">
            <path d="M0.5 0V4" stroke="#000000" strokeOpacity="0.14" />
            <path d="M1.5 0V4" stroke="#ffffff" strokeOpacity="0.12" />
          </pattern>
          <rect {...winding} fill={color} />
          {/* White or black filament still needs an edge. */}
          <rect {...winding} fill={`url(#${turns})`} className="stroke-ink/40" />
          {[4, 46].map((x) => (
            <rect
              key={x}
              x={x}
              y="2"
              width="6"
              height="44"
              rx="2"
              className="fill-[color-mix(in_srgb,var(--sheet),var(--ink)_45%)]"
            />
          ))}
        </>
      )}
    </svg>
  )
}

export const slotName = ({ status, profile, material }: FilamentSlot) =>
  status === 'loaded' ? (profile?.name ?? material ?? t.common.unknown) : t.filament[status]
