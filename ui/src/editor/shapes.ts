/** Simple shapes, as STL files like any other model. */
import { type BufferGeometry, BoxGeometry, CylinderGeometry, SphereGeometry } from 'three'

export type Shape = 'cube' | 'cylinder' | 'sphere'

const make: Record<Shape, () => BufferGeometry> = {
  cube: () => new BoxGeometry(20, 20, 20),
  cylinder: () => new CylinderGeometry(10, 10, 20, 64).rotateX(Math.PI / 2),
  sphere: () => new SphereGeometry(10, 48, 32).rotateX(Math.PI / 2),
}

export function shapeFile(shape: Shape): File {
  const geometry = make[shape]().translate(0, 0, 10).toNonIndexed()
  const points = geometry.getAttribute('position').array
  // A sphere has triangles without area at its poles.
  const facets: number[] = []
  for (let i = 0; i < points.length; i += 9) {
    const corner = (n: number) => `${points[i + n]},${points[i + n + 1]},${points[i + n + 2]}`
    if (new Set([corner(0), corner(3), corner(6)]).size === 3) facets.push(i)
  }
  const view = new DataView(new ArrayBuffer(84 + facets.length * 50))
  view.setUint32(80, facets.length, true)
  facets.forEach((from, facet) => {
    for (let n = 0; n < 9; n++) view.setFloat32(84 + facet * 50 + 12 + n * 4, points[from + n]!, true)
  })
  return new File([view.buffer], `${shape}.stl`)
}
