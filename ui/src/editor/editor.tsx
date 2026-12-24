/** The slicer: a plate to lay out on one side, and how to print it on the other. */
import { ArrowUturnLeftIcon, ArrowUturnRightIcon, ViewfinderCircleIcon } from '@heroicons/react/16/solid'
import { useQuery } from '@tanstack/react-query'
import { useEffect, useMemo, useReducer, useRef, useState } from 'react'
import { Matrix4, Vector3 } from 'three'
import { api } from '../api/client'
import { useAction, usePrinter } from '../api/hooks'
import { keys } from '../api/live'
import type { FilamentSlot, JobCreate, Preferences, PresetCatalog, SettingsCatalog } from '../api/types'
import { LoadError } from '../components/errors'
import { Banner, Button, Field, Loading, Note, Segmented, Select } from '../components/ui'
import { go } from '../route'
import { format, t } from '../text'
import { AddDialog } from './add'
import { drafts } from './drafts'
import { Filaments, fromSlot, materialName } from './filaments'
import { SettingsForm } from './form'
import { decodeGeometry, type Geometry, type Layer, type PartKind } from './mesh'
import { Objects, partName } from './objects'
import {
  ANY_PLA,
  around,
  arrange,
  bestTurn,
  filesOf,
  fromMatrix4,
  fromRequest,
  isOnPlate,
  layFlat,
  type Meshes,
  meshOf,
  namesFilament,
  newId,
  objectBox,
  objectsOf,
  type Part,
  partBox,
  type Plate,
  type PlateObject,
  scaleAlong,
  settle,
  supported,
  toMatrix4,
  toRequest,
  transform,
  turnOf,
  usedMaterials,
  withMaterials,
  withPart,
} from './plate'
import { allSettings, filtered } from './settings'
import { ToolBar, ToolPanel } from './tools'
import { type Actions, type Brush, type Selection, type Tool, type View, Viewport } from './viewport'

/** A stored model, or a job to change and slice again. */
export type Source = { file: string } | { job: string }

const placeOf = (source: Source) => ('job' in source ? `job:${source.job}` : `file:${source.file}`)

async function fetchGeometry(file: string): Promise<[string, Geometry]> {
  return [file, decodeGeometry(await api.geometry(file))]
}

async function openPlate(source: Source): Promise<{ request: JobCreate; meshes: Meshes; restored: boolean }> {
  const load = async (request: JobCreate, restored: boolean) => ({
    request,
    meshes: new Map(await Promise.all(filesOf(request).map(fetchGeometry))),
    restored,
  })
  const draft = drafts.read(placeOf(source))
  // A draft can name a file that is gone by now.
  const opened = draft && (await load(draft, true).catch(() => null))
  if (opened) return opened
  return load('job' in source ? await api.jobRequest(source.job) : { file_id: source.file, plate: 1 }, false)
}

export function Editor({ source, name }: { source: Source; name?: string }) {
  const place = placeOf(source)
  const [attempt, setAttempt] = useState(0)
  const opened = useQuery({
    queryKey: ['plate', place, attempt],
    queryFn: () => openPlate(source),
    staleTime: Number.POSITIVE_INFINITY,
    gcTime: 0,
  })
  const presets = useQuery({ queryKey: keys.presets, queryFn: api.presets })
  const settings = useQuery({ queryKey: ['settings'], queryFn: api.settings, staleTime: Number.POSITIVE_INFINITY })
  const preferences = useQuery({ queryKey: keys.preferences, queryFn: api.preferences })
  const printer = usePrinter()
  const failed = [opened, presets, settings, preferences, printer].find(({ isError }) => isError)
  if (failed) return <LoadError error={failed.error} onRetry={() => void failed.refetch()} />
  if (!opened.data || !presets.data || !settings.data || !preferences.data || !printer.data) return <Loading />
  return (
    <Bench
      key={`${place}${attempt}`}
      place={place}
      name={name}
      opened={opened.data}
      presets={presets.data}
      catalog={settings.data}
      preferences={preferences.data}
      slots={printer.data.filament.slots.filter(({ status }) => status === 'loaded')}
      onStartOver={() => {
        drafts.drop(place)
        setAttempt(attempt + 1)
      }}
    />
  )
}

// ----- history --------------------------------------------------------------

interface History {
  past: Plate[]
  plate: Plate
  future: Plate[]
}
type Step = { change: (plate: Plate) => Plate } | 'undo' | 'redo'
const DEEPEST = 100

function step(history: History, action: Step): History {
  const { past, plate, future } = history
  if (action === 'undo') {
    const last = past.at(-1)
    return last ? { past: past.slice(0, -1), plate: last, future: [plate, ...future] } : history
  }
  if (action === 'redo') {
    const [next, ...rest] = future
    return next ? { past: [...past, plate], plate: next, future: rest } : history
  }
  const changed = action.change(plate)
  return changed === plate ? history : { past: [...past, plate].slice(-DEEPEST), plate: changed, future: [] }
}

/** The plate as the source has it, ready to print with what is in the printer. */
function firstPlate(
  { request, meshes }: { request: JobCreate; meshes: Meshes },
  slots: FilamentSlot[],
  preferences: Preferences,
  isAllowed: (key: string) => boolean,
): Plate {
  const plate = fromRequest(request, meshes, isAllowed)
  const preset = plate.preset ?? preferences.default_process_preset
  if (plate.materials.length) return withMaterials({ ...plate, preset }, meshes)
  const materials = slots.length
    ? slots.map(fromSlot)
    : [ANY_PLA]
  // A model of one colour prints with the filament that is in use.
  const active = Math.max(0, slots.findIndex(({ is_active }) => is_active))
  const isSingle = Math.max(...usedMaterials(plate, meshes)) <= 0
  const objects = isSingle ? plate.objects.map((object) => ({ ...object, material: active })) : plate.objects
  return withMaterials({ ...plate, preset, materials, objects }, meshes)
}

const NOTHING: Selection = { objects: [], part: null }

function Bench({
  place,
  name,
  opened,
  presets,
  catalog,
  preferences,
  slots,
  onStartOver,
}: {
  place: string
  name?: string
  opened: { request: JobCreate; meshes: Meshes; restored: boolean }
  presets: PresetCatalog
  catalog: SettingsCatalog
  preferences: Preferences
  slots: FilamentSlot[]
  onStartOver: () => void
}) {
  const { run, busy } = useAction()
  const perObject = useMemo(
    () => new Set(allSettings(catalog.process).filter(({ per_object }) => per_object).map(({ key }) => key)),
    [catalog],
  )
  const isAllowed = (key: string) => perObject.has(key)
  const [meshes, setMeshes] = useState(opened.meshes)
  const [{ past, plate, future }, dispatch] = useReducer(step, null, () => ({
    past: [],
    plate: firstPlate(opened, slots, preferences, isAllowed),
    future: [],
  }))
  const [selected, setSelection] = useState<Selection>(NOTHING)
  const [tool, setTool] = useState<Tool>('move')
  const [brush, setBrush] = useState<Brush>({ shape: 'sphere', radius: 3, angle: 20, value: 1 })
  const [uniform, setUniform] = useState(true)
  const [tab, setTab] = useState<'plate' | 'settings'>('plate')
  const [scope, setScope] = useState<'plate' | 'selection'>('plate')
  const [adding, setAdding] = useState<PlateObject | 'object' | null>(null)
  const [sourcePlate, setSourcePlate] = useState(0)

  const { objects } = plate
  // What was undone may still be selected.
  const selection = useMemo((): Selection => {
    const present = selected.objects.filter((id) => objects.some((object) => object.id === id))
    const part = objects.find(({ id }) => id === present[0])?.parts.find(({ id }) => id === selected.part)
    return { objects: present, part: present.length === 1 && part ? part.id : null }
  }, [selected, objects])
  const only = selection.objects.length === 1 ? objects.find(({ id }) => id === selection.objects[0])! : null

  /** Without a selection, some tools work on everything. */
  const targets = selection.objects.length ? selection.objects : objects.map(({ id }) => id)

  const change = (change: (plate: Plate) => Plate) => dispatch({ change })
  const changeObjects = (ids: string[], next: (object: PlateObject) => PlateObject) =>
    change((plate) => ({
      ...plate,
      objects: plate.objects.map((object) => (ids.includes(object.id) ? next(object) : object)),
    }))

  const used = useMemo(() => usedMaterials(plate, meshes), [plate, meshes])
  const preset = catalog.presets.process[plate.preset ?? '']
  const processValue = (key: string) => plate.settings[key] ?? preset?.[key]
  const towerWidth = used.size > 1 && processValue('enable_prime_tower') !== '0' ? Number(processValue('prime_tower_width') ?? 35) : null

  // ----- changes to what is selected ------------------------------------

  const moveBy = ({ objects, part }: Selection, by: Matrix4) =>
    changeObjects(objects, (object) => transform(object, part, by, meshes))
  const middleOf = (object: PlateObject) => {
    const part = object.parts.find(({ id }) => id === selection.part)
    return (part ? partBox(object, part, meshes) : objectBox(object, meshes)).getCenter(new Vector3())
  }
  const turnEach = (turn: (object: PlateObject) => Matrix4) =>
    changeObjects(selection.objects, (object) =>
      transform(object, selection.part, around(middleOf(object), turn(object)), meshes),
    )

  const remove = () => {
    const { part } = selection
    if (part === null) {
      change((plate) => ({ ...plate, objects: plate.objects.filter(({ id }) => !selection.objects.includes(id)) }))
    } else {
      const parts = only!.parts.filter(({ id }) => id !== part)
      // Without a part that prints there is no object.
      if (parts.some(({ kind }) => kind === 'normal_part')) changeObjects([only!.id], (object) => ({ ...object, parts }))
      else change((plate) => ({ ...plate, objects: plate.objects.filter(({ id }) => id !== only!.id) }))
    }
    setSelection(NOTHING)
  }

  /** Finds a place for new objects. */
  const bring = (added: PlateObject[], meshes: Meshes) => {
    const ids = added.map(({ id }) => id)
    change((plate) =>
      withMaterials(arrange({ ...plate, objects: [...plate.objects, ...added] }, ids, towerWidth, meshes), meshes),
    )
    setSelection({ objects: ids, part: null })
  }

  const duplicate = () => {
    if (selection.part !== null) return
    const copies = objects.filter(({ id }) => selection.objects.includes(id)).map((object) => ({
      ...object,
      id: newId(),
      parts: object.parts.map((part) => ({ ...part, id: newId() })),
    }))
    bring(copies, meshes)
  }

  const merge = () => {
    const [first, ...others] = objects.filter(({ id }) => selection.objects.includes(id))
    const back = toMatrix4(first!.matrix).invert()
    const parts = others.flatMap((object) =>
      object.parts.map((part): Part => ({
        ...part,
        matrix: fromMatrix4(back.clone().multiply(toMatrix4(object.matrix)).multiply(toMatrix4(part.matrix))),
        name: part.name ?? object.name,
        material: part.kind === 'normal_part' ? (part.material ?? object.material) : null,
        settings: { ...object.settings, ...part.settings },
      })),
    )
    const gone = others.map(({ id }) => id)
    change((plate) => ({
      ...plate,
      objects: plate.objects
        .filter(({ id }) => !gone.includes(id))
        .map((object) => (object.id === first!.id ? { ...object, parts: [...object.parts, ...parts] } : object)),
    }))
    setSelection({ objects: [first!.id], part: null })
  }

  const separate = (object: PlateObject) => {
    const loose = object.parts.map((part, index): PlateObject => ({
      ...object,
      id: newId(),
      name: part.name ?? `${object.name} ${index + 1}`,
      material: part.material ?? object.material,
      settings: { ...object.settings, ...part.settings },
      parts: [{ ...part, kind: 'normal_part', material: null, settings: {} }],
    }))
    // What only changes the object has no use without it.
    const printed = loose.filter((_, index) => object.parts[index]!.kind === 'normal_part')
    change((plate) => ({
      ...plate,
      objects: plate.objects.flatMap((other) =>
        other.id === object.id ? printed.map((piece) => settle(piece, meshes)) : other,
      ),
    }))
    setSelection({ objects: printed.map(({ id }) => id), part: null })
  }

  const add = async (files: string[], kind: PartKind) => {
    const loaded = await Promise.all(files.filter((file) => !meshes.has(file)).map(fetchGeometry))
    const all: Meshes = new Map([...meshes, ...loaded])
    setMeshes(all)
    const arrived = files.flatMap((file) => objectsOf(file, all.get(file)!, 0, isAllowed, all))
    const material = only?.material ?? objects[0]?.material ?? 0
    const isSingle = arrived.every((object) => object.material === 0 && object.parts.every((part) => part.material === null))
    if (adding === 'object' || adding === null) {
      bring(isSingle ? arrived.map((object) => ({ ...object, material })) : arrived, all)
      return
    }
    // The middle of the new part goes to the middle of the object.
    const target = adding
    const middle = objectBox(target, all).getCenter(new Vector3())
    const back = toMatrix4(target.matrix).invert()
    const parts = arrived.flatMap((object) => {
      const move = new Matrix4().makeTranslation(middle.clone().sub(objectBox(object, all).getCenter(new Vector3())))
      return object.parts.map((part): Part => ({
        ...part,
        name: part.name ?? object.name,
        kind,
        matrix: fromMatrix4(back.clone().multiply(move).multiply(toMatrix4(object.matrix)).multiply(toMatrix4(part.matrix))),
      }))
    })
    changeObjects([target.id], (object) => {
      const joined = settle({ ...object, parts: [...object.parts, ...parts] }, all)
      return kind === 'support_enforcer' ? supported(joined, processValue) : joined
    })
    setSelection({ objects: [target.id], part: parts[0]?.id ?? null })
    setTool('move')
    if (kind === 'modifier_part') {
      setTab('settings')
      setScope('selection')
    }
  }

  const clearPaint = (layer: Layer) => {
    changeObjects(targets, (object) => ({
      ...object,
      parts: object.parts.map((part) => {
        const mesh = meshOf(meshes, part)
        return mesh ? { ...part, paint: { ...part.paint, [layer]: new Uint8Array(mesh.triangles.length / 3) } } : part
      }),
    }))
  }

  // ----- keyboard and draft ---------------------------------------------

  const press = (event: KeyboardEvent) => {
    const target = event.target as HTMLElement
    if (target.closest('input, select, textarea, dialog')) return
    const command = event.metaKey || event.ctrlKey
    const key = event.key.toLowerCase()
    const nudge = { arrowleft: [-1, 0], arrowright: [1, 0], arrowup: [0, 1], arrowdown: [0, -1] }[key]
    if (command && key === 'z') dispatch(event.shiftKey ? 'redo' : 'undo')
    else if (command && key === 'y') dispatch('redo')
    else if (command && key === 'd' && selection.objects.length) duplicate()
    else if (command && key === 'a') setSelection({ objects: objects.map(({ id }) => id), part: null })
    else if (command) return
    else if ((key === 'delete' || key === 'backspace') && selection.objects.length) remove()
    else if (key === 'escape') setSelection(NOTHING)
    else if (nudge && selection.objects.length) {
      const reach = event.shiftKey ? 10 : 1
      moveBy(selection, new Matrix4().makeTranslation(nudge[0]! * reach, nudge[1]! * reach, 0))
    } else return
    event.preventDefault()
  }
  const pressed = useRef(press)
  useEffect(() => {
    pressed.current = press
  })
  useEffect(() => {
    const listen = (event: KeyboardEvent) => pressed.current(event)
    addEventListener('keydown', listen)
    return () => removeEventListener('keydown', listen)
  }, [])

  const isChanged = past.length > 0
  const sliced = useRef(false)
  useEffect(() => {
    if (!isChanged) return
    const save = () => sliced.current || drafts.save(place, toRequest(plate, meshes))
    const later = setTimeout(save, 600)
    addEventListener('pagehide', save)
    return () => {
      clearTimeout(later)
      removeEventListener('pagehide', save)
      save()
    }
  }, [plate, meshes, isChanged, place])

  const slice = () =>
    run(async () => {
      const job = await api.createJob(toRequest(plate, meshes))
      sliced.current = true
      drafts.drop(place)
      go({ page: 'job', id: job.id })
    })

  // ----- view -----------------------------------------------------------

  const view: View = {
    plate,
    meshes,
    selection,
    tool,
    brush,
    towerWidth,
    overhang: Number(processValue('support_threshold_angle')) || 30,
  }
  const actions: Actions = {
    select: setSelection,
    transform: moveBy,
    layFlat: (id, normal) => {
      changeObjects([id], (object) => transform(object, null, around(middleOf(object), layFlat(normal)), meshes))
      setSelection({ objects: [id], part: null })
    },
    paint: (id, part, layer, values) =>
      changeObjects([id], (object) => {
        const painted = withPart(object, part, (p) => ({ ...p, paint: { ...p.paint, [layer]: values } }))
        return layer === 'supports' && values.includes(1) ? supported(painted, processValue) : painted
      }),
    moveTower: (tower) => change((plate) => ({ ...plate, tower })),
  }
  const chooseTool = (next: Tool) => {
    setTool(next)
    // Each kind of mark has its own values.
    if (next !== tool) setBrush({ ...brush, value: next === 'color' ? Math.min(2, plate.materials.length) : 1 })
  }

  const part = only?.parts.find(({ id }) => id === selection.part)
  const objectPages = useMemo(() => filtered(catalog.process, ({ per_object }) => !!per_object), [catalog])
  const filamentChoice = { isChoice: namesFilament, names: plate.materials.map(materialName) }
  const source = opened.request.scene ? undefined : opened.meshes.get(opened.request.file_id)
  const problem = !objects.length ? 'empty' : objects.every((object) => isOnPlate(object, meshes)) ? null : 'outside'

  return (
    <div className="grid min-h-0 grid-cols-1 gap-4 md:h-[calc(100dvh-8.5rem)] md:grid-cols-[minmax(0,1fr)_20rem] md:gap-6 xl:grid-cols-[minmax(0,1fr)_24rem]">
      <div className="relative min-w-0">
        <div className="relative isolate h-[48dvh] overflow-hidden rounded-lg bg-sheet md:h-full">
          <Canvas view={view} actions={actions} />
          <div className="absolute top-3 left-3">
            <ToolBar tool={tool} onChange={chooseTool} />
          </div>
          <div className="absolute top-3 right-3 flex gap-1">
            <Button
              icon={ArrowUturnLeftIcon}
              aria-label={t.editor.undo}
              title={t.editor.undo}
              disabled={!past.length}
              onClick={() => dispatch('undo')}
            />
            <Button
              icon={ArrowUturnRightIcon}
              aria-label={t.editor.redo}
              title={t.editor.redo}
              disabled={!future.length}
              onClick={() => dispatch('redo')}
            />
          </div>
        </div>
        <div className="max-md:mt-3 md:absolute md:right-3 md:bottom-3 md:max-w-[calc(100%-5rem)]">
          <ToolPanel
            tool={tool}
            object={only}
            materials={plate.materials}
            meshes={meshes}
            brush={brush}
            uniform={uniform}
            onUniform={setUniform}
            onBrush={(next) => setBrush({ ...brush, ...next })}
            onTurn={(change) => turnEach(() => change)}
            onMove={(change) => moveBy(selection, change)}
            onScale={(factors) =>
              turnEach((object) =>
                scaleAlong(turnOf(object, object.parts.find(({ id }) => id === selection.part)), factors),
              )
            }
            onCenter={() => {
              const box = objectBox(only!, meshes)
              const { x, y } = box.getCenter(new Vector3())
              moveBy({ objects: selection.objects, part: null }, new Matrix4().makeTranslation(-x, -y, 0))
            }}
            onArrange={() => change((plate) => arrange(plate, objects.map(({ id }) => id), towerWidth, meshes))}
            onBestSide={() =>
              changeObjects(targets, (object) =>
                transform(
                  object,
                  null,
                  around(objectBox(object, meshes).getCenter(new Vector3()), bestTurn(object, meshes)),
                  meshes,
                ),
              )
            }
            onClear={clearPaint}
          />
        </div>
      </div>
      <div className="flex min-h-0 min-w-0 flex-col gap-4">
        <h1 className="type-title truncate" title={plate.name ?? name}>
          {plate.name ?? name ?? t.editor.title}
        </h1>
        <Segmented label={t.editor.title} options={t.editor.tabs} value={tab} onChange={setTab} />
        <div className="flex min-h-0 flex-1 flex-col gap-6 md:-mx-2 md:overflow-y-auto md:px-2 md:pb-4">
          {opened.restored && !isChanged && (
            <div className="flex flex-wrap items-center justify-between gap-2">
              <Note>{t.editor.restored}</Note>
              <Button onClick={onStartOver}>{t.editor.startOver}</Button>
            </div>
          )}
          {tab === 'plate' ? (
            <>
              {source && source.plates.length > 1 && (
                <label className="flex items-center gap-4 text-base sm:text-sm">
                  <span className="type-label shrink-0">{t.editor.sourcePlate}</span>
                  <Select
                    value={sourcePlate}
                    onChange={(event) => {
                      const index = Number(event.target.value)
                      setSourcePlate(index)
                      setSelection(NOTHING)
                      change((plate) =>
                        withMaterials({ ...plate, objects: objectsOf(plate.file, source, index, isAllowed, meshes) }, meshes),
                      )
                    }}
                  >
                    {source.plates.map((_, index) => (
                      <option key={index} value={index}>
                        {index + 1}
                      </option>
                    ))}
                  </Select>
                </label>
              )}
              <Objects
                plate={plate}
                meshes={meshes}
                selection={selection}
                onSelect={setSelection}
                onChange={(object) => changeObjects([object.id], () => object)}
                onAdd={(to) => setAdding(to ?? 'object')}
                onDuplicate={duplicate}
                onDelete={remove}
                onMerge={merge}
                onSeparate={separate}
              />
              <Filaments
                materials={plate.materials}
                slots={slots}
                used={used}
                presets={presets}
                catalog={catalog}
                onChange={(materials) => change((plate) => ({ ...plate, materials }))}
              />
            </>
          ) : (
            <>
              <Quality
                presets={presets.process}
                value={plate.preset}
                onChange={(preset) => change((plate) => ({ ...plate, preset }))}
              />
              {only && (
                <Segmented
                  label={t.editor.scope}
                  options={{ plate: t.editor.wholePlate, selection: part ? partName(only, part) : only.name }}
                  value={scope}
                  onChange={setScope}
                />
              )}
              {only && scope === 'selection' ? (
                <SettingsForm
                  key={part?.id ?? only.id}
                  pages={objectPages}
                  settings={(part ?? only).settings}
                  base={(key) => (part ? only.settings[key] : undefined) ?? processValue(key)}
                  filaments={filamentChoice}
                  onChange={(settings) =>
                    changeObjects([only.id], (object) =>
                      part ? withPart(object, part.id, (p) => ({ ...p, settings })) : { ...object, settings },
                    )
                  }
                />
              ) : (
                <SettingsForm
                  pages={catalog.process}
                  settings={plate.settings}
                  base={(key) => preset?.[key]}
                  filaments={filamentChoice}
                  onChange={(settings) => change((plate) => ({ ...plate, settings }))}
                />
              )}
            </>
          )}
        </div>
        <div className="flex flex-col gap-2 max-md:sticky max-md:bottom-[calc(3.5rem+env(safe-area-inset-bottom))] max-md:z-1 max-md:-mx-4 max-md:bg-ground max-md:px-4 max-md:py-3">
          {problem && <Note>{t.editor.problem[problem]}</Note>}
          <div className="grid">
            <Button size="md" look="primary" disabled={busy || problem !== null} onClick={slice}>
              {t.editor.slice}
            </Button>
          </div>
        </div>
      </div>
      {adding && (
        <AddDialog to={adding === 'object' ? null : adding.name} onAdd={add} onClose={() => setAdding(null)} />
      )}
    </div>
  )
}

function Canvas({ view, actions }: { view: View; actions: Actions }) {
  const host = useRef<HTMLDivElement>(null)
  const viewport = useRef<Viewport>(null)
  const latest = useRef(actions)
  const [failed, setFailed] = useState(false)
  useEffect(() => {
    latest.current = actions
  })
  useEffect(() => {
    try {
      viewport.current = new Viewport(host.current!, {
        select: (...given) => latest.current.select(...given),
        transform: (...given) => latest.current.transform(...given),
        layFlat: (...given) => latest.current.layFlat(...given),
        paint: (...given) => latest.current.paint(...given),
        moveTower: (...given) => latest.current.moveTower(...given),
      })
    } catch {
      setFailed(true)
    }
    return () => {
      viewport.current?.dispose()
      viewport.current = null
    }
  }, [])
  useEffect(() => viewport.current?.update(view))
  return (
    <>
      <div ref={host} className="absolute inset-0" />
      {failed ? (
        <div className="absolute inset-x-16 top-3">
          <Banner tone="warning">{t.editor.noWebgl}</Banner>
        </div>
      ) : (
        <div className="absolute bottom-3 left-3">
          <Button
            icon={ViewfinderCircleIcon}
            aria-label={t.editor.home}
            title={t.editor.home}
            onClick={() => viewport.current?.home()}
          />
        </div>
      )}
    </>
  )
}

function Quality({
  presets,
  value,
  onChange,
}: {
  presets: PresetCatalog['process']
  value: string | null
  onChange: (id: string) => void
}) {
  return (
    <Field label={t.editor.quality}>
      {(id) => (
        <Select id={id} value={value ?? ''} onChange={(event) => onChange(event.target.value)}>
          {presets.map(({ id, layer_height_mm }) => (
            <option key={id} value={id}>
              {id.replace(' @Kobra X', '').replace(/ [\d.]+$/, '')}, {t.prepare.layer(format.number(layer_height_mm, 2))}
            </option>
          ))}
        </Select>
      )}
    </Field>
  )
}
