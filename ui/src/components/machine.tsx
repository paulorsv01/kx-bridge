/** Temperatures, speed and filament of the printer. */
import { PencilSquareIcon } from '@heroicons/react/16/solid'
import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'
import { api } from '../api/client'
import { useAction } from '../api/hooks'
import { keys } from '../api/live'
import type { FilamentProfile, FilamentSlot, PrinterState } from '../api/types'
import { isFree } from '../domain/printer'
import { format, t } from '../text'
import { Spool, slotName } from './spool'
import { Button, Dialog, Field, Input, Note, Section, Segmented, Select } from './ui'

const heaters = { nozzle: 300, bed: 120 }
type Heater = keyof typeof heaters

const row = 'flex min-h-12 items-center gap-4 text-base sm:min-h-10 sm:text-sm'

export function Machine({ state }: { state: PrinterState }) {
  const { run, busy } = useAction()
  const [heater, setHeater] = useState<Heater>()
  const online = state.link.status === 'online'
  return (
    <section aria-label={t.machine.title} className="divide-y divide-line border-y border-line">
      {(Object.keys(heaters) as Heater[]).map((heater) => {
        const { current, target } = state.temperatures[heater]
        const heating = !!target && current !== null && current < target - 3
        return (
          <button
            key={heater}
            type="button"
            aria-label={t.machine.edit(t.machine[heater])}
            disabled={!online}
            onClick={() => setHeater(heater)}
            className={`${row} group w-full justify-between text-left transition-colors duration-100 enabled:hover:bg-ink/5`}
          >
            <span className="text-soft">{t.machine[heater]}</span>
            <span className="flex items-center gap-2">
              <span className={`type-label tabular-nums ${heating ? 'text-heat' : ''}`}>
                {target
                  ? t.machine.of(format.degrees(current), format.degrees(target))
                  : `${format.degrees(current)}, ${t.machine.off.toLowerCase()}`}
              </span>
              <PencilSquareIcon className="size-4 fill-soft opacity-60 group-hover:opacity-100" aria-hidden="true" />
            </span>
          </button>
        )
      })}
      <Fan state={state} />
      {online && state.printer.phase === 'printing' && (
        <div className={`${row} justify-between py-1.5`}>
          <span className="text-soft">{t.machine.speed}</span>
          <Segmented
            label={t.machine.speed}
            options={t.machine.modes}
            value={state.speed_mode.mode}
            disabled={busy}
            onChange={(mode) => run(() => api.setSpeedMode(mode))}
          />
        </div>
      )}
      {heater && (
        <TemperatureDialog
          heater={heater}
          target={state.temperatures[heater].target}
          onClose={() => setHeater(undefined)}
        />
      )}
    </section>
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
      <span className="shrink-0 text-soft">{t.machine.fan}</span>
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
        className="min-w-0 flex-1 accent-ink disabled:opacity-50"
      />
      <span className="type-label w-10 shrink-0 text-right tabular-nums">
        {fan === null ? '–' : format.percent(fan / 100)}
      </span>
    </label>
  )
}

function TemperatureDialog({
  heater,
  target,
  onClose,
}: {
  heater: Heater
  target: number | null
  onClose: () => void
}) {
  const { run, busy } = useAction()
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

export function Filaments({ state }: { state: PrinterState }) {
  const [editing, setEditing] = useState<number>()
  const slot = state.filament.slots.find(({ index }) => index === editing)
  return (
    <Section title={t.filament.title}>
      <div className="@container">
        <ul role="list" className="grid grid-cols-1 gap-px overflow-hidden rounded-lg bg-line @md:grid-cols-2 @3xl:grid-cols-4">
          {state.filament.slots.map((slot) => (
            <li key={slot.index} className="bg-sheet">
              <button
                type="button"
                aria-label={t.filament.edit(slot.index + 1)}
                onClick={() => setEditing(slot.index)}
                className="flex size-full items-center gap-4 p-4 text-left -outline-offset-2 transition-colors duration-100 hover:bg-ink/5"
              >
                <Spool color={slot.status === 'loaded' ? slot.color : null} left={slot.remaining_percent} />
                <span className="min-w-0 flex-1 text-base/6 sm:text-sm/5">
                  <span className="type-label block truncate">{slotName(slot)}</span>
                  <span className="block truncate text-soft tabular-nums">
                    {slot.remaining_percent === null
                      ? t.filament.position(slot.index + 1)
                      : `${t.filament.position(slot.index + 1)}, ${t.filament.remaining(slot.remaining_percent)}`}
                  </span>
                  {(slot.activity !== 'idle' || slot.is_active) && (
                    <span className="type-label block truncate">
                      {slot.activity === 'idle' ? t.filament.active : t.filament[slot.activity]}
                    </span>
                  )}
                </span>
              </button>
            </li>
          ))}
        </ul>
      </div>
      {slot && <SlotDialog slot={slot} free={isFree(state)} onClose={() => setEditing(undefined)} />}
    </Section>
  )
}

function SlotDialog({ slot, free, onClose }: { slot: FilamentSlot; free: boolean; onClose: () => void }) {
  const { run, busy } = useAction()
  const { data: profiles = [] } = useQuery({ queryKey: keys.profiles, queryFn: api.profiles })
  const override = slot.profile?.source === 'user_override' ? slot.profile.id : ''
  const [material, setMaterial] = useState(slot.material ?? '')
  const [color, setColor] = useState(slot.color ?? '#ffffff')
  const [profile, setProfile] = useState(override)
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
                      onChange={(event) => {
                        setMaterial(event.target.value)
                        setProfile('')
                      }}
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
                    className="h-12 w-16 rounded-md bg-ground p-1 inset-ring inset-ring-ink/30 disabled:opacity-50 sm:h-10"
                  />
                )}
              </Field>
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
          <Note>{t.filament.emptyText}</Note>
        )}
        <Note>{free ? t.filament.saveHint : t.filament.busy}</Note>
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
