/** Temperatures, speed and filament of the printer. */
import { useQuery } from '@tanstack/react-query'
import { useId, useState } from 'react'
import { api } from '../api/client'
import { useAction } from '../api/hooks'
import { keys } from '../api/live'
import type { FilamentProfile, FilamentSlot, PrinterState } from '../api/types'
import { isFree } from '../domain/printer'
import { format, t } from '../text'
import { Spool, slotName } from './spool'
import { Button, Dialog, Field, Input, Note, Segmented, Select } from './ui'

const heaters = { nozzle: 300, bed: 120 }
type Heater = keyof typeof heaters

/** Too hot to touch, though it no longer heats. */
const HOT = 50

const row = 'flex min-h-12 items-center gap-4 text-base sm:text-sm'

export function Machine({ state }: { state: PrinterState }) {
  const { run, busy } = useAction()
  const [heater, setHeater] = useState<Heater>()
  const online = state.link.status === 'online'
  return (
    <section aria-label={t.machine.title} className="flex flex-col gap-2">
      {!online && <Note>{t.machine.lastKnown}</Note>}
      <div className="grid grid-cols-2 gap-2">
        {(Object.keys(heaters) as Heater[]).map((heater) => (
          <Temperature key={heater} heater={heater} state={state} disabled={!online} onEdit={() => setHeater(heater)} />
        ))}
      </div>
      <div className="divide-y divide-line">
        <Fan state={state} />
        {online && state.printer.phase === 'printing' && (
          <div className={`${row} justify-between py-1.5`}>
            <span className="type-caption text-soft">{t.machine.speed}</span>
            <Segmented
              label={t.machine.speed}
              options={t.machine.modes}
              value={state.speed_mode.mode}
              disabled={busy}
              onChange={(mode) => run(() => api.setSpeedMode(mode))}
            />
          </div>
        )}
      </div>
      {heater && <TemperatureDialog heater={heater} state={state} onClose={() => setHeater(undefined)} />}
    </section>
  )
}

/** What it is now, and how far that is from its target. */
function Temperature({
  heater,
  state,
  disabled,
  onEdit,
}: {
  heater: Heater
  state: PrinterState
  disabled: boolean
  onEdit: () => void
}) {
  const id = useId()
  const { current, target } = state.temperatures[heater]
  const heating = !!target && current !== null && current < target - 3
  const cooling = !target && current !== null && current >= HOT
  const reached = target && current !== null ? Math.min(current / target, 1) : 0
  return (
    <button
      type="button"
      aria-label={t.machine.edit(t.machine[heater])}
      aria-describedby={id}
      disabled={disabled}
      onClick={onEdit}
      className="relative flex min-w-0 flex-col overflow-hidden rounded-lg bg-sheet p-3 text-left -outline-offset-2 transition-colors duration-100 enabled:hover:bg-[color-mix(in_srgb,var(--sheet),var(--ink)_6%)] disabled:opacity-60"
    >
      <span id={id} className="flex flex-col text-base/6 sm:text-sm/5">
        <span className="type-caption text-soft">{t.machine[heater]}</span>
        <span className="type-figure py-1">{format.degrees(current)}</span>
        <span className={heating || cooling ? 'type-label text-heat' : target ? 'type-label text-signal' : 'text-soft'}>
          {target
            ? (heating ? t.machine.heating : t.machine.holding)(format.degrees(target))
            : cooling
              ? t.machine.cooling
              : t.machine.off}
        </span>
      </span>
      {!!target && (
        <span className="absolute inset-x-0 bottom-0 h-1 bg-ink/12" aria-hidden="true">
          <span
            className={`block h-full w-(--reached) ${heating ? 'bg-heat' : 'bg-signal'}`}
            style={{ '--reached': `${reached * 100}%` } as React.CSSProperties}
          />
        </span>
      )}
    </button>
  )
}

function Fan({ state }: { state: PrinterState }) {
  const { run } = useAction()
  const [dragged, setDragged] = useState<number>()
  const fan = dragged ?? state.fan.part_cooling_percent
  const commit = () => {
    if (dragged === undefined) return
    run(() => api.setFan(dragged), { onSettled: () => setDragged(undefined) })
  }
  return (
    <label className={row}>
      <span className="type-caption shrink-0 text-soft">{t.machine.fan}</span>
      <input
        type="range"
        name="fan"
        min={0}
        max={100}
        step={5}
        value={fan ?? 0}
        disabled={state.link.status !== 'online'}
        onChange={(event) => setDragged(Number(event.target.value))}
        onPointerUp={commit}
        onKeyUp={commit}
        onBlur={commit}
        className="h-12 min-w-0 flex-1 accent-signal disabled:opacity-50 sm:h-8"
      />
      <span className="type-label w-10 shrink-0 text-right tabular-nums">
        {fan === null ? '–' : format.percent(fan / 100)}
      </span>
    </label>
  )
}

/** What the loaded filaments ask of a heater, each temperature once. */
function useLoadedTemperatures(heater: Heater, state: PrinterState): [number, string][] {
  const { data: profiles = [] } = useQuery({ queryKey: keys.profiles, queryFn: api.profiles })
  const materials = new Map<number, string>()
  for (const slot of state.filament.slots) {
    const profile = profiles.find(({ id }) => id === slot.profile?.id)
    const degrees = profile && (heater === 'nozzle' ? profile.nozzle_temp : profile.bed_temp)
    if (degrees && !materials.has(degrees)) materials.set(degrees, profile.material_family)
  }
  return [...materials]
}

function TemperatureDialog({ heater, state, onClose }: { heater: Heater; state: PrinterState; onClose: () => void }) {
  const { run, busy } = useAction()
  const presets = useLoadedTemperatures(heater, state)
  const { target } = state.temperatures[heater]
  const [value, setValue] = useState(target ? String(target) : '')
  const max = heaters[heater]
  const apply = (degrees: number) =>
    run(() => api.setTemperatures(heater === 'nozzle' ? { nozzle_target: degrees } : { bed_target: degrees }), {
      onSuccess: onClose,
    })
  return (
    <Dialog title={t.machine.edit(t.machine[heater])} onClose={onClose}>
      <form
        className="flex flex-col gap-5"
        onSubmit={(event) => {
          event.preventDefault()
          apply(Number(value))
        }}
      >
        <Field label={t.machine.label(max)}>
          {(id) => (
            <Input
              id={id}
              name="target"
              type="number"
              inputMode="numeric"
              min={0}
              max={max}
              step={1}
              required
              autoFocus
              value={value}
              onChange={(event) => setValue(event.target.value)}
            />
          )}
        </Field>
        {presets.length > 0 && (
          <div role="group" aria-label={t.machine.presets} className="flex flex-wrap gap-2">
            {presets.map(([degrees, material]) => (
              <Button
                key={degrees}
                look={value === String(degrees) ? 'on' : 'soft'}
                aria-pressed={value === String(degrees)}
                onClick={() => setValue(String(degrees))}
              >
                {`${material}, ${format.degrees(degrees)}`}
              </Button>
            ))}
          </div>
        )}
        <div className="flex justify-end gap-2">
          <Button size="md" disabled={busy || !target} onClick={() => apply(0)}>
            {t.machine.turnOff}
          </Button>
          <Button size="md" look="primary" type="submit" disabled={busy}>
            {t.machine.apply}
          </Button>
        </div>
      </form>
    </Dialog>
  )
}

/** The four spools on their rod over the toolhead. The one in use feeds the plate above it. */
export function Filaments({ state }: { state: PrinterState }) {
  const id = useId()
  const [editing, setEditing] = useState<number>()
  const slot = state.filament.slots.find(({ index }) => index === editing)
  return (
    <section aria-label={t.filament.title} className="@container">
      <ul role="list" className="grid grid-cols-2 @lg:grid-cols-4">
        {state.filament.slots.map((slot) => {
          const color = slot.status === 'loaded' ? slot.color : null
          return (
            <li key={slot.index}>
              <button
                type="button"
                aria-label={t.filament.edit(slot.index + 1)}
                aria-describedby={`${id}${slot.index}`}
                onClick={() => setEditing(slot.index)}
                className="relative isolate flex size-full flex-col gap-2 p-4 text-left -outline-offset-2 transition-colors duration-100 hover:bg-ink/5 @3xl:flex-row @3xl:items-center @3xl:gap-3"
              >
                <span className="absolute inset-x-0 top-9 -z-1 h-2 bg-ink/25 @3xl:top-1/2 @3xl:-mt-1" aria-hidden="true" />
                {slot.is_active && color && (
                  <span
                    className="absolute top-0 left-10.5 -z-1 h-8 w-1 inset-ring inset-ring-ink/40 @3xl:h-1/2"
                    style={{ backgroundColor: color }}
                    aria-hidden="true"
                  />
                )}
                <Spool color={color} left={slot.remaining_percent} />
                <span id={`${id}${slot.index}`} className="grid text-base/6 sm:text-sm/5 @3xl:grid-rows-[1fr_1fr] @3xl:gap-3">
                  <span className="type-label self-end wrap-anywhere @3xl:line-clamp-1" title={slotName(slot)}>
                    {slotName(slot)}
                  </span>
                  <span className="self-start text-soft tabular-nums">
                    {[
                      t.filament.position(slot.index + 1),
                      slot.activity !== 'idle' ? t.filament[slot.activity] : slot.is_active && t.filament.active,
                      slot.remaining_percent !== null && t.filament.remaining(slot.remaining_percent),
                    ]
                      .filter(Boolean)
                      .join(', ')}
                  </span>
                </span>
              </button>
            </li>
          )
        })}
      </ul>
      {slot && <SlotDialog slot={slot} free={isFree(state)} onClose={() => setEditing(undefined)} />}
    </section>
  )
}

const common = ['PLA', 'PETG', 'TPU', 'ABS', 'ASA']

function SlotDialog({ slot, free, onClose }: { slot: FilamentSlot; free: boolean; onClose: () => void }) {
  const { run, busy } = useAction()
  const { data: profiles = [] } = useQuery({ queryKey: keys.profiles, queryFn: api.profiles })
  const override = slot.profile?.source === 'user_override' ? slot.profile.id : ''
  const [material, setMaterial] = useState(slot.material ?? '')
  const [color, setColor] = useState(slot.color ?? '#ffffff')
  const [profile, setProfile] = useState(override)
  const describe = (next: string) => {
    setMaterial(next)
    setProfile('')
  }
  const loaded = slot.status === 'loaded'
  const typed = material.trim().toUpperCase()
  const fits = ({ material_family }: FilamentProfile) =>
    material === (slot.material ?? '') ? material_family === slot.material_family : typed.startsWith(material_family)
  const update = {
    ...(material !== (slot.material ?? '') && { material }),
    ...(color.toLowerCase() !== (slot.color ?? '#ffffff').toLowerCase() && { color: color.toUpperCase() }),
    ...(profile !== override && { profile_id: profile || null }),
  }
  const feed = (direction: 'load' | 'unload') => run(() => api.feedSlot(slot.index, direction), { onSuccess: onClose })
  return (
    <Dialog title={t.filament.position(slot.index + 1)} onClose={onClose}>
      <form
        className="flex flex-col gap-5"
        onSubmit={(event) => {
          event.preventDefault()
          run(() => api.updateSlot(slot.index, update), { onSuccess: onClose })
        }}
      >
        {loaded ? (
          <>
            <div className="flex items-end gap-3">
              <div className="min-w-0 flex-1">
                <Field label={t.filament.material}>
                  {(id) => (
                    <Input
                      id={id}
                      name="material"
                      required
                      disabled={!free}
                      value={material}
                      onChange={(event) => describe(event.target.value)}
                    />
                  )}
                </Field>
              </div>
              <Field label={t.filament.color}>
                {(id) => (
                  <input
                    id={id}
                    name="color"
                    type="color"
                    disabled={!free}
                    value={color}
                    onChange={(event) => setColor(event.target.value)}
                    className="h-12 w-16 rounded-md bg-ground p-1 inset-ring inset-ring-ink/50 disabled:opacity-50 sm:h-10"
                  />
                )}
              </Field>
            </div>
            <div role="group" aria-label={t.filament.common} className="-mt-2 flex flex-wrap gap-2">
              {common.map((name) => (
                <Button
                  key={name}
                  look={typed === name ? 'on' : 'soft'}
                  aria-pressed={typed === name}
                  disabled={!free}
                  onClick={() => describe(name)}
                >
                  {name}
                </Button>
              ))}
            </div>
            <Field label={t.filament.profile}>
              {(id) => (
                <Select id={id} name="profile" value={profile} onChange={(event) => setProfile(event.target.value)}>
                  <option value="">{t.filament.automatic}</option>
                  {profiles.filter(fits).map(({ id, name }) => (
                    <option key={id} value={id}>
                      {name}
                    </option>
                  ))}
                </Select>
              )}
            </Field>
          </>
        ) : (
          <Note>{free ? t.filament.emptyText : t.filament.busyEmpty}</Note>
        )}
        {loaded && <Note>{free ? t.filament.saveHint : t.filament.busy}</Note>}
        <div className="flex flex-wrap items-center gap-2">
          <Button size="md" disabled={!free || busy} onClick={() => feed('load')}>
            {t.filament.load}
          </Button>
          <Button size="md" disabled={!free || busy} onClick={() => feed('unload')}>
            {t.filament.unload}
          </Button>
          <span className="flex-1" />
          <Button size="md" look="primary" type="submit" disabled={busy || !Object.keys(update).length}>
            {t.common.save}
          </Button>
        </div>
      </form>
    </Dialog>
  )
}
