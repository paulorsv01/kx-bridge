import { Matrix4, Quaternion, Vector3 } from 'three'
import { describe, expect, it } from 'vitest'
import { block, model } from '../test/geometry'
import { filtered, parse } from './settings'
import {
  arrange,
  around,
  bestTurn,
  fromRequest,
  isOnPlate,
  type Meshes,
  objectBox,
  objectsOf,
  type Plate,
  scaleAlong,
  supported,
  toRequest,
  transform,
  turned,
  usedMaterials,
  withMaterials,
} from './plate'

const FILE = 'a'.repeat(64)
const meshes: Meshes = new Map([[FILE, model(block(40, 20, 10), block(10, 10, 80))]])
const open = (): Plate => fromRequest({ file_id: FILE, plate: 1, materials: [{ material: 'PLA' }] }, meshes, () => true)
const box = (plate: Plate, index: number) => objectBox(plate.objects[index]!, meshes)
const quarter = (axis: Vector3) => new Matrix4().makeRotationAxis(axis, Math.PI / 2)

describe('moving', () => {
  it('stays on the plate after a turn', () => {
    const [object] = open().objects
    const center = objectBox(object!, meshes).getCenter(new Vector3())
    const { min, max } = objectBox(transform(object!, null, around(center, quarter(new Vector3(0, 1, 0))), meshes), meshes)
    expect(min.z).toBeCloseTo(0)
    expect(max.z).toBeCloseTo(40)
  })

  it('moves a part in plate directions, however the object is turned', () => {
    const plate = open()
    const [first, second] = plate.objects
    const object = { ...first!, parts: [...first!.parts, ...second!.parts] }
    const standing = transform(object, null, quarter(new Vector3(0, 0, 1)), meshes)
    const moved = transform(standing, second!.parts[0]!.id, new Matrix4().makeTranslation(100, 0, 0), meshes)
    expect(objectBox(moved, meshes).max.x - objectBox(standing, meshes).max.x).toBeCloseTo(100)
    expect(moved.matrix).toEqual(standing.matrix)
  })

  // Catches a turned object being skewed when its width changes.
  it('scales along the axes of the object', () => {
    const turn = new Matrix4().makeRotationZ(Math.PI / 4)
    const object = transform(open().objects[0]!, null, turn, meshes)
    const wider = transform(object, null, scaleAlong(turned(object.matrix), new Vector3(2, 1, 1)), meshes)
    const scale = new Vector3()
    const rotation = new Quaternion()
    const m = wider.matrix
    new Matrix4().set(m[0]!, m[3]!, m[6]!, 0, m[1]!, m[4]!, m[7]!, 0, m[2]!, m[5]!, m[8]!, 0, 0, 0, 0, 1).decompose(new Vector3(), rotation, scale)
    expect(scale.toArray().map((n) => Math.round(n * 1000) / 1000)).toEqual([2, 1, 1])
    expect(rotation.angleTo(turned(object.matrix))).toBeCloseTo(0)
  })

  it('lays a tall block on its side', () => {
    const [, tall] = open().objects
    const { min, max } = objectBox(transform(tall!, null, bestTurn(tall!, meshes), meshes), meshes)
    expect(max.z - min.z).toBeCloseTo(10)
  })
})

describe('arranging', () => {
  it('leaves room between objects and around the prime tower, and moves only what it should', () => {
    const plate = open()
    const [fixed, moving] = plate.objects
    const copies = [1, 2, 3, 4, 5].map((n) => ({ ...moving!, id: `copy ${n}` }))
    const crowded = { ...plate, objects: [fixed!, moving!, ...copies] }
    const ids = [moving!.id, ...copies.map(({ id }) => id)]
    const arranged = arrange(crowded, ids, 35, meshes)
    expect(arranged.objects[0]).toBe(fixed)
    const boxes = arranged.objects.map((_, index) => box(arranged, index))
    boxes.forEach((a, i) =>
      boxes.slice(i + 1).forEach((b) => expect(a.clone().expandByScalar(4.9).intersectsBox(b)).toBe(false)),
    )
    expect(boxes.every(({ max }) => max.x < plate.tower[0] || max.y < plate.tower[1])).toBe(true)
  })

  it('leaves beside the plate what does not fit', () => {
    const big: Meshes = new Map([[FILE, model(block(250, 250, 5), block(100, 100, 5))]])
    const plate = { ...open(), objects: objectsOf(FILE, big.get(FILE)!, 0, () => true, big) }
    const arranged = arrange(plate, plate.objects.map(({ id }) => id), null, big)
    expect(arranged.objects.map((object) => isOnPlate(object, big))).toEqual([true, false])
  })
})

it('turns supports on for what is marked, without adding any that nobody asked for', () => {
  const [object] = open().objects
  const preset: Record<string, string> = { enable_support: '0', support_type: 'normal(auto)' }
  expect(supported(object!, (key) => preset[key]).settings).toEqual({ enable_support: '1', support_type: 'normal(manual)' })
  expect(supported(object!, () => '1')).toBe(object)
})

describe('the request', () => {
  it('opens again as it was sent', () => {
    const plate = open()
    const [object] = plate.objects
    const part = { ...object!.parts[0]!, material: 1, paint: { color: Uint8Array.from({ length: 12 }, (_, i) => (i < 2 ? 3 : 0)) } }
    const changed = withMaterials(
      { ...plate, settings: { wall_loops: '4' }, objects: [{ ...object!, settings: { brim_type: 'no_brim' }, parts: [part] }] },
      meshes,
    )
    const request = toRequest(changed, meshes)
    expect(request.materials).toHaveLength(3)
    expect(request.scene!.objects[0]!.parts[0]!.painting).toEqual({ color: [[0, 2, 3]] })
    expect(toRequest(fromRequest(request, meshes, () => true), meshes)).toEqual(request)
  })

  it('counts the filaments that settings and paint name', () => {
    const plate = { ...open(), settings: { support_filament: '3', wall_loops: '4' } }
    expect(usedMaterials(plate, meshes)).toEqual(new Set([0, 2]))
  })

  it('leaves out the settings a file has and the bridge does not take', () => {
    const geometry = model(block(1, 1, 1))
    geometry.objects[0]!.settings = { wall_loops: '3', post_process: 'rm -rf /' }
    const [object] = objectsOf(FILE, geometry, 0, (key) => key === 'wall_loops', new Map([[FILE, geometry]]))
    expect(object!.settings).toEqual({ wall_loops: '3' })
  })
})

describe('a setting', () => {
  const setting = { key: 'k', label: 'L', help: '', level: 'simple', kind: 'number', min: 0, max: 10, per_object: true } as const
  it.each([
    ['number', '2,5', '2.5'],
    ['number', '11', null],
    ['number', '5%', null],
    ['integer', '2.5', null],
    ['percent', '7', '7%'],
    ['percent', '7%', '7%'],
    ['number_or_percent', '105%', '105%'],
    ['number_or_percent', '11', null],
    ['number', '', null],
  ] as const)('of kind %s takes %s as %s', (kind, text, value) => {
    expect(parse({ ...setting, kind }, text)).toBe(value)
  })

  it('does not leave empty pages behind', () => {
    expect(filtered([{ title: 'P', groups: [{ title: 'G', settings: [setting] }] }], () => false)).toEqual([])
  })
})
