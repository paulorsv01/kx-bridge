/** What stands on the plate, and how it moves. The origin is the plate's middle, in mm. */
import { Box3, Matrix4, Quaternion, Vector3 } from 'three'
import type { JobCreate, MaterialRequest, Settings } from '../api/types'
import { fromRuns, type Geometry, type Layer, layers, type Matrix, type Mesh, normalsFor, type Paint, type PartKind, toRuns } from './mesh'

/** The Kobra X prints 260 mm in every direction. */
export const BED = 260
const GAP = 5
export const MAX_MATERIALS = 4

export interface Part {
  id: string
  name: string | null
  file: string
  mesh: number
  matrix: Matrix
  kind: PartKind
  /** Null means the object's. */
  material: number | null
  settings: Settings
  /** Only the layers that differ from the file's. */
  paint: Paint
}

export interface PlateObject {
  id: string
  name: string
  matrix: Matrix
  material: number
  settings: Settings
  parts: Part[]
}

export interface Material {
  material: string
  color: string | null
  /** The printer's slot, or null for any that fits. */
  slot: number | null
  settings: Settings
}

/** Until someone chooses. */
export const ANY_PLA: Material = { material: 'PLA', color: null, slot: null, settings: {} }

export interface Plate {
  file: string
  name: string | null
  preset: string | null
  settings: Settings
  materials: Material[]
  objects: PlateObject[]
  tower: [number, number]
}

/** The meshes of every file in use, by file id. */
export type Meshes = ReadonlyMap<string, Geometry>

export const IDENTITY: Matrix = [1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]
/** Where the bridge puts it too. */
export const TOWER: [number, number] = [65, 55]

let last = 0
export const newId = () => `${++last}`

export const toMatrix4 = (m: Matrix) =>
  new Matrix4().set(m[0]!, m[3]!, m[6]!, m[9]!, m[1]!, m[4]!, m[7]!, m[10]!, m[2]!, m[5]!, m[8]!, m[11]!, 0, 0, 0, 1)

export function fromMatrix4({ elements: e }: Matrix4): Matrix {
  return [0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14].map((i) => e[i]!)
}

export const meshOf = (meshes: Meshes, part: Part): Mesh | undefined => meshes.get(part.file)?.meshes[part.mesh]

// ----- size -----------------------------------------------------------------

function boxOf(parts: Part[], outer: Matrix, meshes: Meshes): Box3 {
  const box = new Box3()
  const point = new Vector3()
  for (const part of parts) {
    const vertices = meshOf(meshes, part)?.vertices
    if (!vertices) continue
    const matrix = toMatrix4(outer).multiply(toMatrix4(part.matrix))
    for (let i = 0; i < vertices.length; i += 3) {
      box.expandByPoint(point.fromArray(vertices, i).applyMatrix4(matrix))
    }
  }
  return box
}

const boxes = new WeakMap<PlateObject, Box3>()

/** What the object prints, without modifiers and the like. */
export function objectBox(object: PlateObject, meshes: Meshes): Box3 {
  let box = boxes.get(object)
  if (!box) {
    box = boxOf(object.parts.filter(({ kind }) => kind === 'normal_part'), object.matrix, meshes)
    boxes.set(object, box)
  }
  return box
}

export const partBox = (object: PlateObject, part: Part, meshes: Meshes) => boxOf([part], object.matrix, meshes)

const TOLERANCE = 0.01
export function isOnPlate(object: PlateObject, meshes: Meshes): boolean {
  const { min, max } = objectBox(object, meshes)
  const edge = BED / 2 + TOLERANCE
  return min.x >= -edge && min.y >= -edge && max.x <= edge && max.y <= edge && max.z <= BED + TOLERANCE
}

// ----- moving ---------------------------------------------------------------

/** Puts the object's lowest point on the plate. */
export function settle(object: PlateObject, meshes: Meshes): PlateObject {
  const { min } = objectBox(object, meshes)
  if (!Number.isFinite(min.z) || Math.abs(min.z) < 1e-6) return object
  const matrix = [...object.matrix]
  matrix[11]! -= min.z
  return { ...object, matrix }
}

export const withPart = (object: PlateObject, id: string, next: (part: Part) => Part): PlateObject => ({
  ...object,
  parts: object.parts.map((part) => (part.id === id ? next(part) : part)),
})

/** Applies a change in plate coordinates to an object, or to one part inside it. */
export function transform(object: PlateObject, part: string | null, change: Matrix4, meshes: Meshes): PlateObject {
  const own = toMatrix4(object.matrix)
  if (part === null) return settle({ ...object, matrix: fromMatrix4(own.premultiply(change)) }, meshes)
  const inside = own.clone().invert().multiply(change).multiply(own)
  const moved = withPart(object, part, (p) => ({ ...p, matrix: fromMatrix4(toMatrix4(p.matrix).premultiply(inside)) }))
  return settle(moved, meshes)
}

/** `change` as if `center` were the origin. */
export const around = (center: Vector3, change: Matrix4) =>
  new Matrix4()
    .makeTranslation(center)
    .multiply(change)
    .multiply(new Matrix4().makeTranslation(center.clone().negate()))

export function turned(matrix: Matrix): Quaternion {
  const rotation = new Quaternion()
  toMatrix4(matrix).decompose(new Vector3(), rotation, new Vector3())
  return rotation
}

/** How an object, or one part of it, is turned on the plate. */
export const turnOf = (object: PlateObject, part?: Part) =>
  turned(part ? fromMatrix4(toMatrix4(object.matrix).multiply(toMatrix4(part.matrix))) : object.matrix)

/** Scales along the axes of the object itself, so that it keeps its angles. */
export function scaleAlong(rotation: Quaternion, factors: Vector3): Matrix4 {
  const turn = new Matrix4().makeRotationFromQuaternion(rotation)
  return turn.clone().scale(factors).multiply(turn.invert())
}

const DOWN = new Vector3(0, 0, -1)
/** Turns the face with this normal, in plate coordinates, to the plate. */
export const layFlat = (normal: Vector3) =>
  new Matrix4().makeRotationFromQuaternion(new Quaternion().setFromUnitVectors(normal.clone().normalize(), DOWN))

/** The turn that leaves the least to support and the most on the plate. */
export function bestTurn(object: PlateObject, meshes: Meshes): Matrix4 {
  // Flat areas by the direction they face.
  const areas = new Map<string, { normal: Vector3; area: number }>()
  const faces: { normal: Vector3; center: Vector3; area: number }[] = []
  const [a, b, c] = [new Vector3(), new Vector3(), new Vector3()]
  for (const part of object.parts) {
    const mesh = meshOf(meshes, part)
    if (!mesh || part.kind !== 'normal_part') continue
    const matrix = toMatrix4(object.matrix).multiply(toMatrix4(part.matrix))
    const step = Math.max(1, Math.floor(mesh.triangles.length / 3 / 60_000))
    for (let t = 0; t < mesh.triangles.length; t += 3 * step) {
      for (const [i, corner] of [a, b, c].entries()) {
        corner.fromArray(mesh.vertices, mesh.triangles[t + i]! * 3).applyMatrix4(matrix)
      }
      const center = a.clone().add(b).add(c).divideScalar(3)
      const normal = b.sub(a).cross(c.sub(a)).clone()
      const area = normal.length() / 2
      if (area === 0) continue
      if (matrix.determinant() < 0) normal.negate()
      normal.normalize()
      faces.push({ normal, center, area })
      const key = normal.toArray().map((n) => Math.round(n * 50)).join()
      const known = areas.get(key)
      if (known) known.area += area
      else areas.set(key, { normal, area })
    }
  }
  const largest = [...areas.values()].sort((x, y) => y.area - x.area).slice(0, 24)
  const candidates = [DOWN, ...largest.map(({ normal }) => normal)]
  let best = { cost: Number.POSITIVE_INFINITY, normal: DOWN }
  for (const normal of candidates) {
    const bottom = faces.reduce((most, { center }) => Math.max(most, center.dot(normal)), Number.NEGATIVE_INFINITY)
    let cost = 0
    for (const face of faces) {
      const facing = face.normal.dot(normal)
      if (facing > 0.999 && bottom - face.center.dot(normal) < 0.1) cost -= face.area
      else if (facing > Math.SQRT1_2) cost += 2 * face.area
    }
    // As it stands wins a tie.
    if (cost < best.cost - 1e-3) best = { cost, normal }
  }
  return layFlat(best.normal)
}

// ----- arranging ------------------------------------------------------------

interface Rect {
  x: number
  y: number
  w: number
  h: number
}

const spots: [number, number][] = []
for (let x = -BED / 2; x <= BED / 2; x += 5) for (let y = -BED / 2; y <= BED / 2; y += 5) spots.push([x, y])
spots.sort(([ax, ay], [bx, by]) => ax * ax + ay * ay - bx * bx - by * by)

/** The free middle nearest to the plate's middle, or null when nothing is left. */
function findSpot(w: number, h: number, taken: Rect[]): [number, number] | null {
  const fits = ([x, y]: [number, number]) =>
    Math.abs(x) + w / 2 <= BED / 2 &&
    Math.abs(y) + h / 2 <= BED / 2 &&
    taken.every((r) => Math.abs(r.x - x) >= (r.w + w) / 2 + GAP || Math.abs(r.y - y) >= (r.h + h) / 2 + GAP)
  return spots.find(fits) ?? null
}

/** An estimate: its depth depends on how much the slicer purges. */
export const TOWER_DEPTH = 25
const towerRect = ({ tower: [x, y] }: Plate, width: number): Rect => ({
  x: x + width / 2,
  y: y + TOWER_DEPTH / 2,
  w: width,
  h: TOWER_DEPTH,
})

function rectOf(object: PlateObject, meshes: Meshes): Rect {
  const { min, max } = objectBox(object, meshes)
  return { x: (min.x + max.x) / 2, y: (min.y + max.y) / 2, w: max.x - min.x, h: max.y - min.y }
}

function moveTo(object: PlateObject, [x, y]: [number, number], meshes: Meshes): PlateObject {
  const from = rectOf(object, meshes)
  return transform(object, null, new Matrix4().makeTranslation(x - from.x, y - from.y, 0), meshes)
}

/** Places the `ids` anew, the largest first, around everything else. */
export function arrange(plate: Plate, ids: string[], towerWidth: number | null, meshes: Meshes): Plate {
  const taken = plate.objects.filter(({ id }) => !ids.includes(id)).map((object) => rectOf(object, meshes))
  if (towerWidth !== null) taken.push(towerRect(plate, towerWidth))
  const placed = new Map<string, PlateObject>()
  const area = (object: PlateObject) => rectOf(object, meshes).w * rectOf(object, meshes).h
  for (const object of plate.objects.filter(({ id }) => ids.includes(id)).sort((a, b) => area(b) - area(a))) {
    const { w, h } = rectOf(object, meshes)
    // What does not fit waits beside the plate, where it is seen.
    const spot = findSpot(w, h, taken) ?? [BED / 2 + GAP + w / 2, 0]
    taken.push({ x: spot[0], y: spot[1], w, h })
    placed.set(object.id, moveTo(object, spot, meshes))
  }
  return { ...plate, objects: plate.objects.map((object) => placed.get(object.id) ?? object) }
}

// ----- files and jobs -------------------------------------------------------

/** The settings an object may have; a file can carry others. */
export type Allowed = (key: string) => boolean

export function objectsOf(file: string, geometry: Geometry, plate: number, isAllowed: Allowed, meshes: Meshes): PlateObject[] {
  const allowed = (settings: Settings) => Object.fromEntries(Object.entries(settings).filter(([key]) => isAllowed(key)))
  return (geometry.plates[plate] ?? []).map(({ object: index, matrix }) => {
    const { name, paint_index, settings, parts } = geometry.objects[index]!
    return settle(
      {
        id: newId(),
        name,
        matrix,
        material: Math.min(paint_index, MAX_MATERIALS - 1),
        settings: allowed(settings),
        parts: parts.map((part) => ({
          id: newId(),
          name: part.name,
          file,
          mesh: part.mesh,
          matrix: part.matrix,
          kind: part.kind,
          material: part.paint_index,
          settings: allowed(part.settings),
          paint: {},
        })),
      },
      meshes,
    )
  })
}

export const paintOf = (part: Part, meshes: Meshes, layer: Layer) =>
  part.paint[layer] ?? meshOf(meshes, part)?.paint[layer]

/** The process settings that name a filament, counted from 1. 0 leaves the choice to the slicer. */
export const namesFilament = (key: string) => /^(support|support_interface|wipe_tower)_filament$|_filament_id$/.test(key)

/** The filaments the plate prints with, by their place in `materials`. */
export function usedMaterials(plate: Plate, meshes: Meshes): Set<number> {
  const used = new Set<number>()
  const fromSettings = (settings: Settings) => {
    for (const [key, value] of Object.entries(settings)) if (namesFilament(key) && +value > 0) used.add(+value - 1)
  }
  fromSettings(plate.settings)
  for (const object of plate.objects) {
    fromSettings(object.settings)
    for (const part of object.parts) {
      fromSettings(part.settings)
      if (part.kind !== 'normal_part') continue
      used.add(part.material ?? object.material)
      for (const value of new Set(paintOf(part, meshes, 'color'))) if (value) used.add(value - 1)
    }
  }
  return used
}

export function toRequest(plate: Plate, meshes: Meshes): JobCreate {
  const materials = plate.materials.slice(0, Math.max(0, ...usedMaterials(plate, meshes)) + 1)
  const given = (settings: Settings) => (Object.keys(settings).length ? { settings } : {})
  return {
    file_id: plate.file,
    ...(plate.name !== null && { name: plate.name }),
    ...(plate.preset !== null && { process_preset: plate.preset }),
    plate: 1,
    materials: materials.map(({ material, color, slot }, paint_index): MaterialRequest => ({
      paint_index,
      material,
      color,
      ...(slot !== null && { slot_index: slot }),
    })),
    process_settings: plate.settings,
    filament_settings: materials.map(({ settings }) => settings),
    scene: {
      prime_tower: plate.tower,
      objects: plate.objects.map((object) => ({
        name: object.name,
        matrix: [...object.matrix],
        paint_index: object.material,
        ...given(object.settings),
        parts: object.parts.map((part) => {
          const painted = layers.filter((layer) => part.paint[layer])
          return {
            ...(part.name !== null && { name: part.name }),
            file_id: part.file,
            mesh: part.mesh,
            matrix: [...part.matrix],
            kind: part.kind,
            ...(part.material !== null && { paint_index: part.material }),
            ...given(part.settings),
            ...(painted.length && {
              painting: Object.fromEntries(painted.map((layer) => [layer, toRuns(part.paint[layer]!)])),
            }),
          }
        }),
      })),
    },
  }
}

/** The files whose meshes a request needs. */
export const filesOf = ({ file_id, scene }: JobCreate) => [
  ...new Set(scene ? scene.objects.flatMap(({ parts }) => parts.map((part) => part.file_id)) : [file_id]),
]

/** A plate from the request of a job. Without a scene, it is the file as it comes. */
export function fromRequest(request: JobCreate, meshes: Meshes, isAllowed: Allowed): Plate {
  const { file_id, scene, materials = [], filament_settings = [] } = request
  const objects = scene
    ? scene.objects.map((object): PlateObject => ({
        id: newId(),
        name: object.name,
        matrix: object.matrix,
        material: object.paint_index ?? 0,
        settings: object.settings ?? {},
        parts: object.parts.map((part): Part => {
          const count = (meshes.get(part.file_id)?.meshes[part.mesh ?? 0]?.triangles.length ?? 0) / 3
          const paint = Object.entries(part.painting ?? {}).map(([layer, runs]) => [layer, fromRuns(runs, count)])
          return {
            id: newId(),
            name: part.name ?? null,
            file: part.file_id,
            mesh: part.mesh ?? 0,
            matrix: part.matrix ?? IDENTITY,
            kind: part.kind ?? 'normal_part',
            material: part.paint_index ?? null,
            settings: part.settings ?? {},
            paint: Object.fromEntries(paint),
          }
        }),
      }))
    : objectsOf(file_id, meshes.get(file_id)!, (request.plate ?? 1) - 1, isAllowed, meshes)
  return {
    file: file_id,
    name: request.name ?? null,
    preset: request.process_preset ?? null,
    settings: request.process_settings ?? {},
    materials: materials.map(({ material, color, slot_index }, index) => ({
      material,
      color: color ?? null,
      slot: slot_index ?? null,
      settings: filament_settings[index] ?? {},
    })),
    objects,
    tower: (scene?.prime_tower as [number, number] | undefined) ?? TOWER,
  }
}

/** Every filament that something names has to exist. */
export function withMaterials(plate: Plate, meshes: Meshes): Plate {
  const needed = Math.min(MAX_MATERIALS, Math.max(0, ...usedMaterials(plate, meshes)) + 1)
  const materials = [...plate.materials]
  while (materials.length < needed) materials.push(ANY_PLA)
  return { ...plate, materials }
}

/** Marks for supports do nothing while supports are off, so this turns them on where there are marks. */
export function supported(object: PlateObject, processValue: (key: string) => string | undefined): PlateObject {
  const value = (key: string) => object.settings[key] ?? processValue(key)
  if (value('enable_support') === '1') return object
  const type = (value('support_type') ?? 'tree(auto)').replace('(auto)', '(manual)')
  return { ...object, settings: { ...object.settings, enable_support: '1', support_type: type } }
}

/** The triangles that need support when printed as they are, steeper than `angle` degrees from the plate. */
export function overhangs(object: PlateObject, part: Part, mesh: Mesh, angle: number): (triangle: number) => boolean {
  const matrix = toMatrix4(object.matrix).multiply(toMatrix4(part.matrix))
  const normal = normalsFor(mesh)
  const turn = matrix.clone().invert().transpose()
  const flip = matrix.determinant() < 0 ? -1 : 1
  const limit = -Math.cos((angle * Math.PI) / 180)
  const n = new Vector3()
  return (triangle) => n.fromArray(normal, triangle * 3).transformDirection(turn).z * flip < limit
}
