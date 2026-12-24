import type { Geometry, Mesh } from '../editor/mesh'

/** A block with its corner at the origin, two triangles a side. The first two are its bottom. */
export function block(width: number, depth: number, height: number): Mesh {
  const vertices = [0, 1, 2, 3, 4, 5, 6, 7].flatMap((i) => [i & 1 ? width : 0, i & 2 ? depth : 0, i & 4 ? height : 0])
  const sides = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]]
  const triangles = sides.flatMap(([a, b, c, d]) => [a!, b!, c!, a!, c!, d!])
  return { vertices: Float32Array.from(vertices), triangles: Uint32Array.from(triangles), paint: {} }
}

const IDENTITY = [1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]

/** A file with one object of one part for each mesh, side by side on its first plate. */
export const model = (...meshes: Mesh[]): Geometry => ({
  meshes,
  objects: meshes.map((_, mesh) => ({
    name: `part ${mesh}`,
    paint_index: 0,
    settings: {},
    parts: [{ name: null, mesh, matrix: IDENTITY, kind: 'normal_part', paint_index: null, settings: {} }],
  })),
  plates: [meshes.map((_, object) => ({ object, matrix: [...IDENTITY.slice(0, 9), object * 50, 0, 0] }))],
})

/** As the bridge sends it. */
export function encode({ meshes, objects, plates }: Geometry): ArrayBuffer {
  const header = {
    meshes: meshes.map(({ vertices, triangles, paint }) => ({
      vertices: vertices.length / 3,
      triangles: triangles.length / 3,
      painted: Object.keys(paint),
    })),
    objects,
    plates,
  }
  let json = JSON.stringify(header)
  json = json.padEnd(Math.ceil(json.length / 4) * 4)
  const chunks: Uint8Array[] = [new Uint8Array(Uint32Array.of(json.length).buffer), Uint8Array.from(json, (c) => c.charCodeAt(0))]
  for (const { vertices, triangles, paint } of meshes) {
    chunks.push(new Uint8Array(vertices.buffer), new Uint8Array(triangles.buffer), ...Object.values(paint))
    const size = Object.values(paint).reduce((sum, layer) => sum + layer.length, 0)
    chunks.push(new Uint8Array(-size & 3))
  }
  const bytes = new Uint8Array(chunks.reduce((sum, chunk) => sum + chunk.length, 0))
  let at = 0
  for (const chunk of chunks) {
    bytes.set(chunk, at)
    at += chunk.length
  }
  return bytes.buffer
}
