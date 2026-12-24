/** The slicer: a plate to lay out on one side, and how to print it on the other. */
import { AdjustmentsHorizontalIcon, ArrowLeftIcon } from '@heroicons/react/16/solid'
import {
  ArrowUturnLeftIcon,
  ArrowUturnRightIcon,
  Squares2X2Icon,
  ViewfinderCircleIcon,
} from '@heroicons/react/20/solid'
import { useQuery } from '@tanstack/react-query'
import { type ReactNode, useEffect, useId, useMemo, useReducer, useRef, useState, useSyncExternalStore } from 'react'
import { Matrix4, Vector3 } from 'three'
import { api } from '../api/client'
import { useAction, usePrinter } from '../api/hooks'
import { keys } from '../api/live'
import type { FilamentSlot, JobCreate, Preferences, PresetCatalog, Settings, SettingsCatalog } from '../api/types'
import { LoadError } from '../components/errors'
import { EmptyPlate } from '../components/printed'
import { Banner, Button, Loading, Note, Segmented, Select } from '../components/ui'
import { Workspace } from '../components/workspace'
import { go } from '../route'
import { format, t } from '../text'
import { AddDialog } from './add'
import { CommonSettings } from './common'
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
import { shortcuts, StageButton, StageGroup, ToolBar, toolPanel, tools } from './tools'
import { type Actions, type Brush, isPaint, type Selection, type Tool, type View, Viewport } from './viewport'

/** A stored model, or a job to change and slice again. */
type Source = { file: string } | { job: string }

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
  if (failed) {
    return (
      <div className="p-6">
        <LoadError error={failed.error} onRetry={() => void failed.refetch()} />
      </div>
    )
  }
  if (!opened.data || !presets.data || !settings.data || !preferences.data || !printer.data) {
    return (
      <Workspace stage={<EmptyPlate />}>
        {name && <h1 className="type-title wrap-anywhere">{name}</h1>}
        <Loading />
      </Workspace>
    )
  }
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

const isMac = /Mac|iP/.test(navigator.platform)
const withCommand = (key: string) => (isMac ? `⌘${key}` : `Ctrl ${key}`)

const onResize = (changed: () => void) => {
  addEventListener('resize', changed)
  return () => removeEventListener('resize', changed)
}
/** From `md` on, as in Workspace: the plate has room for a panel. */
const useIsWide = () => useSyncExternalStore(onResize, () => innerWidth >= 768)

const NOTHING: Selection = { objects: [], part: null }
const PROBLEM = 'slice-problem'
/** The tools and the panel of one, with the space around them. */
const PANEL_WIDTH = 352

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
  const isWide = useIsWide()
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
  const [showsAll, setShowsAll] = useState(false)
  /** The focus goes back to the button that opened all settings. */
  const [wasAll, setWasAll] = useState(false)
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
      setShowsAll(true)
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

  const arrangeAll = () => change((plate) => arrange(plate, objects.map(({ id }) => id), towerWidth, meshes))
  const findBestSide = () =>
    changeObjects(targets, (object) =>
      transform(
        object,
        null,
        around(objectBox(object, meshes).getCenter(new Vector3()), bestTurn(object, meshes)),
        meshes,
      ),
    )

  const chooseTool = (next: Tool) => {
    setTool(next)
    // With one object there is nothing to choose.
    if (['move', 'rotate', 'scale'].includes(next) && !selection.objects.length && objects.length === 1) {
      setSelection({ objects: [objects[0]!.id], part: null })
    }
    // Each kind of mark has its own values.
    if (next !== tool) setBrush({ ...brush, value: next === 'color' ? Math.min(2, plate.materials.length) : 1 })
  }

  // ----- keyboard and draft ---------------------------------------------

  const press = (event: KeyboardEvent) => {
    const target = event.target as HTMLElement
    if (target.closest('select, textarea, dialog, input:not([type=radio], [type=checkbox], [type=range])')) return
    // A radio button or a slider needs its own keys.
    const isControl = !!target.closest('input')
    const command = event.metaKey || event.ctrlKey
    const key = event.key.toLowerCase()
    const nudge = { arrowleft: [-1, 0], arrowright: [1, 0], arrowup: [0, 1], arrowdown: [0, -1] }[key]
    const chosen = tools.find((tool) => shortcuts[tool].toLowerCase() === key)
    if (command && key === 'z') dispatch(event.shiftKey ? 'redo' : 'undo')
    else if (command && key === 'y') dispatch('redo')
    else if (command && key === 'd' && selection.objects.length) duplicate()
    else if (command && key === 'a') setSelection({ objects: objects.map(({ id }) => id), part: null })
    else if (command || event.altKey) return
    else if ((key === 'delete' || key === 'backspace') && selection.objects.length) remove()
    else if (key === 'escape' && isPaint(tool)) setTool('move')
    else if (key === 'escape') setSelection(NOTHING)
    else if (key === 'a') arrangeAll()
    else if (key === 'q') findBestSide()
    else if (chosen) chooseTool(chosen)
    else if (nudge && !isControl && selection.objects.length) {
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
    panelWidth: isWide ? PANEL_WIDTH : 0,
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
  const part = only?.parts.find(({ id }) => id === selection.part)
  const objectPages = useMemo(() => filtered(catalog.process, ({ per_object }) => !!per_object), [catalog])
  const source = opened.request.scene ? undefined : opened.meshes.get(opened.request.file_id)
  const problem = !objects.length ? 'empty' : objects.every((object) => isOnPlate(object, meshes)) ? null : 'outside'

  /** The settings of the plate, or of what is selected. */
  const scoped =
    only && scope === 'selection'
      ? {
          pages: objectPages,
          settings: (part ?? only).settings,
          base: (key: string) => (part ? only.settings[key] : undefined) ?? processValue(key),
          onChange: (settings: Settings) =>
            changeObjects([only.id], (object) =>
              part ? withPart(object, part.id, (p) => ({ ...p, settings })) : { ...object, settings },
            ),
        }
      : {
          pages: catalog.process,
          settings: plate.settings,
          base: (key: string) => preset?.[key],
          onChange: (settings: Settings) => change((plate) => ({ ...plate, settings })),
        }
  const changes = Object.keys(scoped.settings).length
  const whatPrints = (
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
    </>
  )

  const panel =
    objects.length > 0 &&
    toolPanel({
      tool,
      object: only,
      selection,
      materials: plate.materials,
      meshes,
      brush,
      uniform,
      onUniform: setUniform,
      onBrush: (next) => setBrush({ ...brush, ...next }),
      onTurn: (change) => turnEach(() => change),
      onMove: (change) => moveBy(selection, change),
      onScale: (factors) =>
        turnEach((object) => scaleAlong(turnOf(object, object.parts.find(({ id }) => id === selection.part)), factors)),
      onCenter: () => {
        const { x, y } = objectBox(only!, meshes).getCenter(new Vector3())
        moveBy({ objects: selection.objects, part: null }, new Matrix4().makeTranslation(-x, -y, 0))
      },
      onBestSide: findBestSide,
      onClear: clearPaint,
    })

  return (
    <>
      <Workspace
        stage={
          <Canvas view={view} actions={actions} onArrange={arrangeAll}>
            <div className="absolute top-3 right-3">
              <StageGroup>
                <StageButton
                  tip="below"
                  label={t.editor.undo}
                  keys={withCommand('Z')}
                  disabled={!past.length}
                  onClick={() => dispatch('undo')}
                >
                  <ArrowUturnLeftIcon className="size-5 fill-current" aria-hidden="true" />
                </StageButton>
                <StageButton
                  tip="below"
                  label={t.editor.redo}
                  keys={withCommand('Y')}
                  disabled={!future.length}
                  onClick={() => dispatch('redo')}
                >
                  <ArrowUturnRightIcon className="size-5 fill-current" aria-hidden="true" />
                </StageButton>
              </StageGroup>
            </div>
            <div className="pointer-events-none absolute inset-3 flex items-start gap-2 max-md:items-end">
              <ToolBar tool={tool} hasPanel={!!panel} onChange={chooseTool} />
              {isWide && panel && (
                <div className="flex h-full flex-col">
                  {/* Beside its tool, or higher when the panel needs the room. */}
                  <div className="min-h-0" style={{ flexBasis: `calc(var(--tool) * ${tools.indexOf(tool)})` }} />
                  <div className="pointer-events-auto shrink-0">{panel}</div>
                </div>
              )}
            </div>
          </Canvas>
        }
        foot={
          <div className="flex flex-col gap-3">
            {problem && (
              <div id={PROBLEM}>
                <Note>{t.editor.problem[problem]}</Note>
              </div>
            )}
            <Button
              size="md"
              look="primary"
              disabled={busy || problem !== null}
              aria-describedby={problem ? PROBLEM : undefined}
              onClick={slice}
            >
              {t.editor.slice}
            </Button>
          </div>
        }
      >
        {!isWide && !showsAll && panel && (
          <div className="-mx-4 -mt-4 border-b border-line bg-sheet sm:-mx-6 sm:-mt-6">{panel}</div>
        )}
        {showsAll ? (
          <>
            <div className="flex items-center gap-2">
              <Button
                look="ghost"
                icon={ArrowLeftIcon}
                aria-label={t.editor.back}
                title={t.editor.back}
                autoFocus
                onClick={() => {
                  setShowsAll(false)
                  setWasAll(true)
                }}
              />
              <h1 className="type-title">{t.editor.allSettings}</h1>
            </div>
            {whatPrints}
            <SettingsForm
              key={only && scope === 'selection' ? (part ?? only).id : 'plate'}
              {...scoped}
              filaments={{ isChoice: namesFilament, names: plate.materials.map(materialName) }}
            />
          </>
        ) : (
          <>
            <h1 className="type-title wrap-anywhere">{plate.name ?? name ?? t.editor.title}</h1>
            {opened.restored && !isChanged && (
              <div className="flex flex-wrap items-center justify-between gap-2">
                <Note>{t.editor.restored}</Note>
                <Button onClick={onStartOver}>{t.editor.startOver}</Button>
              </div>
            )}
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
            <section className="flex flex-col gap-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <h2 className="type-label text-base sm:text-sm">
                  {t.editor.settings}
                  {changes > 0 && <span className="ml-2 text-signal">{t.editor.changed(changes)}</span>}
                </h2>
                <Button icon={AdjustmentsHorizontalIcon} autoFocus={wasAll} onClick={() => setShowsAll(true)}>
                  {t.editor.allSettings}
                </Button>
              </div>
              {whatPrints}
              <CommonSettings {...scoped} />
            </section>
          </>
        )}
      </Workspace>
      {adding && (
        <AddDialog to={adding === 'object' ? null : adding.name} onAdd={add} onClose={() => setAdding(null)} />
      )}
    </>
  )
}

/** Its buttons are `size-(--tool)`. */
function Canvas({
  view,
  actions,
  onArrange,
  children,
}: {
  view: View
  actions: Actions
  onArrange: () => void
  children: ReactNode
}) {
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
    <div className="absolute inset-0 [--tool:--spacing(9)] pointer-coarse:[--tool:--spacing(12)]">
      <div ref={host} className="absolute inset-0" />
      {failed && (
        <div className="absolute inset-x-3 top-20 bg-ground md:left-20">
          <Banner tone="warning">{t.editor.noWebgl}</Banner>
        </div>
      )}
      <div className="absolute max-md:top-3 max-md:left-3 md:right-3 md:bottom-3">
        <StageGroup>
          <StageButton tip="above" label={t.editor.home} disabled={failed} onClick={() => viewport.current?.home()}>
            <ViewfinderCircleIcon className="size-5 fill-current" aria-hidden="true" />
          </StageButton>
          <StageButton
            tip="above"
            label={t.editor.arrange}
            keys="A"
            disabled={!view.plate.objects.length}
            onClick={onArrange}
          >
            <Squares2X2Icon className="size-5 fill-current" aria-hidden="true" />
          </StageButton>
        </StageGroup>
      </div>
      {children}
    </div>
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
  const id = useId()
  return (
    <div className="flex items-center gap-4 text-base sm:text-sm">
      <label htmlFor={id}>{t.editor.quality}</label>
      <div className="min-w-0 flex-1">
        <Select id={id} value={value ?? ''} onChange={(event) => onChange(event.target.value)}>
          {presets.map(({ id, layer_height_mm }) => (
            <option key={id} value={id}>
              {t.editor.preset(id.replace(' @Kobra X', '').replace(/ [\d.]+$/, ''), format.number(layer_height_mm, 2))}
            </option>
          ))}
        </Select>
      </div>
    </div>
  )
}
