/** The filaments a plate can print with, numbered as on the plate. */
import { readable } from '../color'
import { PlusIcon } from '@heroicons/react/16/solid'
import { useState } from 'react'
import type { FilamentSlot, PresetCatalog, SettingsCatalog } from '../api/types'
import { slotName } from '../components/spool'
import { Button, Dialog, Field, Input, Select } from '../components/ui'
import { t } from '../text'
import { SettingsForm } from './form'
import { ANY_PLA, MAX_MATERIALS, type Material } from './plate'

export const materialName = ({ material, color }: Material, index: number) =>
  t.editor.filament(index + 1, color ? material : `${material}, ${t.editor.anyColor.toLowerCase()}`)

export const fromSlot = (slot: FilamentSlot): Material => ({
  material: slot.material_family ?? slot.material ?? 'PLA',
  color: slot.color,
  slot: slot.index,
  settings: {},
})

export function Swatch({ color, small, children }: { color: string | null; small?: boolean; children?: string }) {
  return (
    <span
      className={`type-label inline-flex shrink-0 items-center justify-center rounded-full text-sm tabular-nums inset-ring inset-ring-ink/30 ${small ? 'size-3' : 'size-6'}`}
      style={color ? { backgroundColor: color, color: readable(color) } : undefined}
      aria-hidden="true"
    >
      {children}
    </span>
  )
}

/** The filament of one thing: the number in its colour, over a native list. */
export function FilamentPick({
  label,
  materials,
  value,
  inherited,
  onChange,
}: {
  label: string
  materials: Material[]
  value: number | null
  /** What null stands for. Without it, null is no choice. */
  inherited?: number
  onChange: (value: number | null) => void
}) {
  const shown = value ?? inherited ?? 0
  return (
    <span className="relative flex h-12 shrink-0 items-center gap-1.5 rounded-md px-2 text-soft outline-signal hover:bg-ink/8 has-focus-visible:outline-2 sm:h-8" title={label}>
      <Swatch color={materials[shown]?.color ?? null}>{`${shown + 1}`}</Swatch>
      <svg viewBox="0 0 8 5" width="8" height="5" fill="none" aria-hidden="true" className="stroke-current">
        <path d="M.5.5 4 4 7.5.5" />
      </svg>
      <select
        aria-label={label}
        value={value ?? ''}
        onChange={(event) => onChange(event.target.value === '' ? null : Number(event.target.value))}
        className="absolute inset-0 cursor-pointer appearance-none text-base opacity-0 *:bg-sheet *:text-ink"
      >
        {inherited !== undefined && <option value="">{t.editor.likeObject}</option>}
        {materials.map((material, index) => (
          <option key={index} value={index}>
            {materialName(material, index)}
          </option>
        ))}
      </select>
    </span>
  )
}

export function Filaments({
  materials,
  slots,
  used,
  presets,
  catalog,
  onChange,
}: {
  materials: Material[]
  slots: FilamentSlot[]
  used: ReadonlySet<number>
  presets: PresetCatalog
  catalog: SettingsCatalog
  onChange: (materials: Material[]) => void
}) {
  const [editing, setEditing] = useState<number>()
  const current = editing === undefined ? undefined : materials[editing]
  const isLast = editing === materials.length - 1
  return (
    <section className="flex flex-col gap-3">
      <h2 className="type-label text-base sm:text-sm">{t.editor.filaments}</h2>
      <ul role="list" className="grid grid-cols-2 gap-2">
        {materials.map((material, index) => {
          const slot = slots.find((slot) => slot.index === material.slot)
          const changes = Object.keys(material.settings).length
          return (
            <li key={index} className="flex min-w-0">
              <button
                type="button"
                onClick={() => setEditing(index)}
                className={`flex min-h-14 min-w-0 flex-1 items-center gap-2 rounded-lg px-2 py-2 text-left text-base/5 inset-ring inset-ring-line transition-colors duration-100 sm:min-h-12 sm:text-sm/5 ${
                  used.has(index)
                    ? 'bg-sheet hover:bg-[color-mix(in_srgb,var(--sheet),var(--ink)_8%)]'
                    : 'text-soft hover:bg-ink/5 hover:text-ink'
                }`}
              >
                <Swatch color={material.color}>{`${index + 1}`}</Swatch>
                <span className="min-w-0 flex-1 wrap-anywhere">
                  <span className="sr-only">{t.editor.editFilament(index + 1)}, </span>
                  <span className="block">{slot ? slotName(slot) : material.material}</span>
                  <span className="block text-soft">
                    {material.slot === null ? t.editor.anySlot : t.filament.position(material.slot + 1)}
                  </span>
                  {changes > 0 && <span className="block text-signal">{t.editor.changed(changes)}</span>}
                </span>
              </button>
            </li>
          )
        })}
        {materials.length < MAX_MATERIALS && (
          <li className="grid *:min-h-14 sm:*:min-h-12">
            <Button
              look="ghost"
              icon={PlusIcon}
              onClick={() => {
                const free = slots.find(({ index }) => !materials.some(({ slot }) => slot === index))
                onChange([...materials, free ? fromSlot(free) : ANY_PLA])
                if (!free) setEditing(materials.length)
              }}
            >
              {t.editor.addFilament}
            </Button>
          </li>
        )}
      </ul>
      {current && (
        <FilamentDialog
          index={editing!}
          material={current}
          slots={slots}
          presets={presets}
          catalog={catalog}
          onChange={(next) => onChange(materials.map((material, index) => (index === editing ? next : material)))}
          // The others are known by their number.
          onRemove={
            isLast && materials.length > 1 && !used.has(editing!)
              ? () => {
                  onChange(materials.slice(0, -1))
                  setEditing(undefined)
                }
              : undefined
          }
          onClose={() => setEditing(undefined)}
        />
      )}
    </section>
  )
}

function FilamentDialog({
  index,
  material,
  slots,
  presets,
  catalog,
  onChange,
  onRemove,
  onClose,
}: {
  index: number
  material: Material
  slots: FilamentSlot[]
  presets: PresetCatalog
  catalog: SettingsCatalog
  onChange: (material: Material) => void
  onRemove?: () => void
  onClose: () => void
}) {
  const families = [...new Set([material.material, ...presets.filament.map(({ material_family }) => material_family)])]
  const preset = presets.filament.find(({ material_family }) => material_family === material.material) ?? presets.filament[0]
  const values = preset && catalog.presets.filament[preset.id]
  return (
    <Dialog title={t.editor.editFilament(index + 1)} onClose={onClose}>
      <Field label={t.editor.source}>
        {(id) => (
          <Select
            id={id}
            value={material.slot ?? ''}
            onChange={(event) => {
              const slot = slots.find(({ index }) => `${index}` === event.target.value)
              onChange(slot ? { ...fromSlot(slot), settings: material.settings } : { ...material, slot: null })
            }}
          >
            {slots.map((slot) => (
              <option key={slot.index} value={slot.index}>
                {t.editor.slot(slot.index + 1, slotName(slot))}
              </option>
            ))}
            <option value="">{t.editor.anySlot}</option>
          </Select>
        )}
      </Field>
      {material.slot === null && (
        <div className="grid grid-cols-2 gap-4">
          <Field label={t.editor.material}>
            {(id) => (
              <Select id={id} value={material.material} onChange={(event) => onChange({ ...material, material: event.target.value })}>
                {families.map((family) => (
                  <option key={family}>{family}</option>
                ))}
              </Select>
            )}
          </Field>
          <Field label={t.editor.color}>
            {(id) => (
              <Input
                id={id}
                type="color"
                value={material.color ?? '#808080'}
                onChange={(event) => onChange({ ...material, color: event.target.value.toUpperCase() })}
              />
            )}
          </Field>
        </div>
      )}
      <SettingsForm
        pages={catalog.filament}
        settings={material.settings}
        base={(key) => values?.[key]}
        onChange={(settings) => onChange({ ...material, settings })}
      />
      {onRemove && (
        <div>
          <Button look="ghost" onClick={onRemove}>
            {t.editor.removeFilament}
          </Button>
        </div>
      )}
    </Dialog>
  )
}
