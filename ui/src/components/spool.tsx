/** Filament, shown as the spool that sits on the printer. */
import type { FilamentSlot } from '../api/types'
import { t } from '../text'
import { useId } from 'react'

export function Spool({ color, left = null }: { color: string | null; left?: number | null }) {
  // The winding reaches from the hub (9) to the rim (21).
  const width = 12 * Math.max(0.12, (left ?? 100) / 100)
  return (
    <svg viewBox="0 0 48 48" className="size-12 shrink-0" aria-hidden="true">
      {color === null ? (
        <circle cx="24" cy="24" r="21" className="fill-none stroke-soft" strokeWidth="1.5" strokeDasharray="4 4" />
      ) : (
        <>
          <circle cx="24" cy="24" r="23" className="fill-ink/20" />
          <circle cx="24" cy="24" r={9 + width / 2} fill="none" stroke={color} strokeWidth={width} />
          {/* White or black filament still needs an edge. */}
          <circle cx="24" cy="24" r={9 + width} fill="none" className="stroke-ink/35" strokeWidth="0.75" />
          <circle cx="24" cy="24" r="9" className="fill-sheet stroke-ink/35" strokeWidth="0.75" />
          <circle cx="24" cy="24" r="4" className="fill-ink/35" />
        </>
      )}
    </svg>
  )
}

export const slotName = ({ status, profile, material }: FilamentSlot) =>
  status === 'loaded' ? (profile?.name ?? material ?? t.common.unknown) : t.filament[status]

/** One loaded spool out of a few, as native radio buttons. */
export function SpoolPicker({
  label,
  color,
  slots,
  value,
  onChange,
}: {
  label: string
  /** The color the file asks for. */
  color: string | null
  slots: FilamentSlot[]
  value: number | null
  onChange: (index: number) => void
}) {
  const name = useId()
  return (
    <fieldset className="flex flex-col gap-2">
      <legend className="type-label mb-2 flex items-center gap-2 text-base sm:text-sm">
        {color && <span aria-hidden="true" style={{ background: color }} className="size-4 shrink-0 rounded-full inset-ring inset-ring-ink/25" />}
        {label}
      </legend>
      {slots.map((slot) => (
        <label
          key={slot.index}
          className="flex min-h-14 cursor-pointer items-center gap-3 rounded-md px-3 py-1.5 inset-ring inset-ring-line outline-live transition-colors duration-100 hover:bg-ink/5 has-checked:bg-ink/8 has-checked:inset-ring-2 has-checked:inset-ring-ink has-focus-visible:outline-2 has-focus-visible:outline-offset-2"
        >
          <input
            type="radio"
            name={name}
            required
            value={slot.index}
            checked={value === slot.index}
            onChange={() => onChange(slot.index)}
            className="sr-only"
          />
          <Spool color={slot.color} left={slot.remaining_percent} />
          <span className="min-w-0 text-base/6 sm:text-sm/5">
            <span className="type-label block truncate">{slotName(slot)}</span>
            <span className="block text-soft">{t.filament.position(slot.index + 1)}</span>
          </span>
        </label>
      ))}
    </fieldset>
  )
}
