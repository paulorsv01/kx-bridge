/** The meshes of a stored model, as `getFileGeometry` sends them. */
import type { Settings } from '../api/types'

export type Matrix = readonly number[]
export type PartKind = 'normal_part' | 'negative_part' | 'modifier_part' | 'support_enforcer' | 'support_blocker'
export const layers = ['supports', 'seam', 'color'] as const
export type Layer = (typeof layers)[number]
/** One value for each triangle. 0 is unpainted. */
export type Paint = Partial<Record<Layer, Uint8Array>>

export interface Mesh {
  vertices: Float32Array
  triangles: Uint32Array
  /** What the file has painted. */
  paint: Paint
}

export interface Geometry {
  meshes: Mesh[]
  objects: {
    name: string
    paint_index: number
    settings: Settings
    parts: {
      name: string | null
      mesh: number
      matrix: Matrix
      kind: PartKind
      paint_index: number | null
      settings: Settings
    }[]
  }[]
  plates: { object: number; matrix: Matrix }[][]
}

/** A JSON header after its length, and where the data behind it starts. */
export function readHeader<T>(buffer: ArrayBuffer): { header: T; at: number } {
  const length = new DataView(buffer).getUint32(0, true)
  const header = JSON.parse(new TextDecoder().decode(new Uint8Array(buffer, 4, length))) as T
  return { header, at: 4 + length }
}

export function decodeGeometry(buffer: ArrayBuffer): Geometry {
  type Header = Omit<Geometry, 'meshes'> & { meshes: { vertices: number; triangles: number; painted: Layer[] }[] }
  const { header, at: start } = readHeader<Header>(buffer)
  let at = start
  const meshes = header.meshes.map(({ vertices, triangles, painted }): Mesh => {
    const mesh: Mesh = {
      vertices: new Float32Array(buffer, at, vertices * 3),
      triangles: new Uint32Array(buffer, at + vertices * 12, triangles * 3),
      paint: {},
    }
    at += vertices * 12 + triangles * 12
    for (const layer of painted) {
      mesh.paint[layer] = new Uint8Array(buffer, at, triangles)
      at += triangles
    }
    at = Math.ceil(at / 4) * 4
    return mesh
  })
  return { ...header, meshes }
}

/**
 * The triangle across each edge, three for each triangle, or -1. An edge that
 * more than two triangles share connects only two of them.
 */
export function neighbours({ triangles, vertices }: Mesh): Int32Array {
  const result = new Int32Array(triangles.length).fill(-1)
  const open = new Map<number, number>()
  const count = vertices.length / 3
  for (let edge = 0; edge < triangles.length; edge++) {
    const a = triangles[edge]!
    const b = triangles[edge % 3 === 2 ? edge - 2 : edge + 1]!
    const key = Math.min(a, b) * count + Math.max(a, b)
    const other = open.get(key)
    if (other === undefined) {
      open.set(key, edge)
    } else {
      open.delete(key)
      result[edge] = Math.floor(other / 3)
      result[other] = Math.floor(edge / 3)
    }
  }
  return result
}

/** The unit normal of each triangle. */
export function normals({ triangles, vertices }: Mesh): Float32Array {
  const result = new Float32Array(triangles.length)
  for (let t = 0; t < triangles.length; t += 3) {
    const [a, b, c] = [triangles[t]! * 3, triangles[t + 1]! * 3, triangles[t + 2]! * 3]
    const [ax, ay, az] = [vertices[a]!, vertices[a + 1]!, vertices[a + 2]!]
    const [ux, uy, uz] = [vertices[b]! - ax, vertices[b + 1]! - ay, vertices[b + 2]! - az]
    const [vx, vy, vz] = [vertices[c]! - ax, vertices[c + 1]! - ay, vertices[c + 2]! - az]
    const [x, y, z] = [uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx]
    const length = Math.hypot(x, y, z) || 1
    result[t] = x / length
    result[t + 1] = y / length
    result[t + 2] = z / length
  }
  return result
}

/** The triangles around `start` that bend away from their neighbour by less than `angle` degrees. */
export function smoothArea(mesh: Mesh, start: number, angle: number): number[] {
  const across = cached(acrossOf, mesh, neighbours)
  const normal = normalsFor(mesh)
  const limit = Math.cos((angle * Math.PI) / 180) - 1e-6
  const seen = new Uint8Array(mesh.triangles.length / 3)
  const found = [start]
  seen[start] = 1
  for (let i = 0; i < found.length; i++) {
    const t = found[i]! * 3
    for (let side = 0; side < 3; side++) {
      const next = across[t + side]!
      if (next < 0 || seen[next]) continue
      const n = next * 3
      const cos = normal[t]! * normal[n]! + normal[t + 1]! * normal[n + 1]! + normal[t + 2]! * normal[n + 2]!
      if (cos < limit) continue
      seen[next] = 1
      found.push(next)
    }
  }
  return found
}

const acrossOf = new WeakMap<Mesh, Int32Array>()
const normalsOf = new WeakMap<Mesh, Float32Array>()
export const normalsFor = (mesh: Mesh) => cached(normalsOf, mesh, normals)

function cached<K extends object, V>(cache: WeakMap<K, V>, key: K, make: (key: K) => V): V {
  let value = cache.get(key)
  if (value === undefined) {
    value = make(key)
    cache.set(key, value)
  }
  return value
}

/** `[first triangle, how many, value]` for each run of a painted value. */
export function toRuns(values: Uint8Array): [number, number, number][] {
  const runs: [number, number, number][] = []
  for (let i = 0; i < values.length; ) {
    const value = values[i]!
    let end = i + 1
    while (values[end] === value) end++
    if (value) runs.push([i, end - i, value])
    i = end
  }
  return runs
}

export function fromRuns(runs: number[][], triangles: number): Uint8Array {
  const values = new Uint8Array(triangles)
  for (const [first, count, value] of runs) values.fill(value!, first, first! + count!)
  return values
}
