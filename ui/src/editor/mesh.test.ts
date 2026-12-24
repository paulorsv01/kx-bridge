import { Mesh as Mesh3D, Vector3 } from 'three'
import { expect, it } from 'vitest'
import { block, encode, model } from '../test/geometry'
import { decodeGeometry, fromRuns, smoothArea, toRuns } from './mesh'
import { touched } from './viewport'

it('reads the meshes and what each has painted', () => {
  const painted = { ...block(1, 2, 3), paint: { seam: Uint8Array.of(...Array(11).fill(0), 2) } }
  const geometry = model(painted, block(4, 5, 6))
  const read = decodeGeometry(encode(geometry))
  expect(read.objects).toEqual(geometry.objects)
  expect([...read.meshes[0]!.paint.seam!]).toEqual([...painted.paint.seam])
  expect([...read.meshes[1]!.vertices]).toEqual([...geometry.meshes[1]!.vertices])
  expect([...read.meshes[1]!.triangles]).toEqual([...geometry.meshes[1]!.triangles])
})

it('writes paint as runs and reads it back', () => {
  const values = Uint8Array.of(0, 1, 1, 2, 0, 0, 3)
  expect(toRuns(values)).toEqual([[1, 2, 1], [3, 1, 2], [6, 1, 3]])
  expect(fromRuns(toRuns(values), 7)).toEqual(values)
})

it('fills a face up to its edges, and over them when the angle allows', () => {
  const mesh = block(10, 10, 10)
  expect(smoothArea(mesh, 0, 20).sort()).toEqual([0, 1])
  expect(smoothArea(mesh, 0, 91)).toHaveLength(12)
})

// Catches paint landing on the wrong triangles: the search tree keeps them in its own order.
it('paints what the brush touches, on the side it is on', () => {
  const mesh = block(10, 10, 1)
  const target = new Mesh3D()
  target.matrixWorld.makeScale(2, 2, 2).setPosition(100, 0, 0)
  const top = [2, 3]
  // On the diagonal of the top, 3 mm above the bottom's own two triangles.
  expect([...new Set(touched(target, mesh, new Vector3(110, 10, 2), 2, 3))].sort()).toEqual(top)
  // Next to one corner, the ball is too small to reach the other triangle.
  expect(touched(target, mesh, new Vector3(119, 1, 2), 2, 1).filter((facet) => facet !== 2)).toEqual([])
})
