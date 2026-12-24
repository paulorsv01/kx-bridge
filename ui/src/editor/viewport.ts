/** The editor's view: shows a plate, and turns the pointer into changes to it. */
import {
  Box3,
  Box3Helper,
  BoxGeometry,
  BufferAttribute,
  BufferGeometry,
  Color,
  DoubleSide,
  Group,
  LineBasicMaterial,
  Matrix4,
  Mesh as Mesh3D,
  MeshBasicMaterial,
  MeshLambertMaterial,
  Object3D,
  Plane,
  Raycaster,
  Sphere,
  SphereGeometry,
  Vector3,
} from 'three'
import { TransformControls } from 'three/addons/controls/TransformControls.js'
import { acceleratedRaycast, MeshBVH } from 'three-mesh-bvh'
import { type Layer, layers, type Mesh, normalsFor, smoothArea } from './mesh'
import {
  isOnPlate,
  type Meshes,
  meshOf,
  objectBox,
  overhangs,
  type Part,
  paintOf,
  partBox,
  type Plate,
  type PlateObject,
  TOWER_DEPTH,
  toMatrix4,
  turnOf,
} from './plate'
import { Stage3D } from './stage3d'

export type Tool = 'move' | 'rotate' | 'scale' | 'flat' | Layer
export interface Selection {
  objects: string[]
  part: string | null
}
export interface Brush {
  shape: 'sphere' | 'area' | 'facet'
  /** In mm. */
  radius: number
  /** In degrees, for `area`. */
  angle: number
  /** 0 erases. */
  value: number
}
export interface View {
  plate: Plate
  meshes: Meshes
  selection: Selection
  tool: Tool
  brush: Brush
  /** The prime tower's width, or null when there is none. */
  towerWidth: number | null
  /** Steeper than this needs support, in degrees. */
  overhang: number
}
export interface Actions {
  select: (selection: Selection) => void
  transform: (selection: Selection, change: Matrix4) => void
  layFlat: (object: string, normal: Vector3) => void
  paint: (object: string, part: string, layer: Layer, values: Uint8Array) => void
  moveTower: (at: [number, number]) => void
}

Mesh3D.prototype.raycast = acceleratedRaycast

export const isPaint = (tool: Tool): tool is Layer => (layers as readonly Tool[]).includes(tool)

/** Each mesh once, with a corner of its own for every triangle, so that each can have a colour. */
const shapes = new WeakMap<Mesh, { position: BufferAttribute; tree: MeshBVH }>()
function shapeOf(mesh: Mesh) {
  let shape = shapes.get(mesh)
  if (!shape) {
    const corners = new Float32Array(mesh.triangles.length * 3)
    for (let i = 0; i < mesh.triangles.length; i++) {
      const vertex = mesh.triangles[i]! * 3
      corners[i * 3] = mesh.vertices[vertex]!
      corners[i * 3 + 1] = mesh.vertices[vertex + 1]!
      corners[i * 3 + 2] = mesh.vertices[vertex + 2]!
    }
    const position = new BufferAttribute(corners, 3)
    const geometry = new BufferGeometry().setAttribute('position', position)
    shape = { position, tree: new MeshBVH(geometry, { indirect: true }) }
    shapes.set(mesh, shape)
  }
  return shape
}

type PartMesh = Mesh3D<BufferGeometry, MeshLambertMaterial> & { userData: { object: string; part: string } }

type Gesture =
  | { kind: 'move'; start: Vector3; plane: Plane; ids: string[]; clicked: Selection; change: Matrix4 | null }
  | { kind: 'tower'; start: Vector3; plane: Plane }
  | { kind: 'paint'; target: PartMesh; mesh: Mesh; layer: Layer; values: Uint8Array; value: number }
  | { kind: 'press'; x: number; y: number }

export class Viewport extends Stage3D {
  private view: View | null = null
  private readonly groups = new Map<string, { source: PlateObject; group: Group }>()
  private readonly raycaster = new Raycaster()
  private readonly gizmo: TransformControls
  private readonly pivot = new Object3D()
  private pivotStart = new Matrix4()
  private gesture: Gesture | null = null
  private readonly frameBox = new Box3Helper(new Box3())
  private readonly tower = new Mesh3D(
    new BoxGeometry(1, 1, 1),
    new MeshLambertMaterial({ transparent: true, opacity: 0.45 }),
  )
  private readonly cursor = new Mesh3D(
    new SphereGeometry(1, 24, 16),
    new MeshBasicMaterial({ transparent: true, opacity: 0.3, depthWrite: false }),
  )

  constructor(
    host: HTMLElement,
    private readonly act: Actions,
  ) {
    let gizmo!: TransformControls
    super(host, (camera, canvas) => {
      // The order decides who gets the pointer: the handles, then the objects, then the camera.
      gizmo = new TransformControls(camera, canvas)
      canvas.addEventListener('pointerdown', (event) => this.down(event))
      canvas.addEventListener('pointermove', (event) => this.moved(event))
      canvas.addEventListener('pointerup', (event) => this.up(event))
      canvas.addEventListener('pointercancel', () => this.cancel())
      canvas.addEventListener('pointerleave', () => this.hideCursor())
    })
    this.gizmo = gizmo
    this.raycaster.firstHitOnly = true
    gizmo.setSize(0.9)
    gizmo.setRotationSnap(Math.PI / 36)
    gizmo.addEventListener('change', this.invalidate)
    gizmo.addEventListener('mouseDown', () => {
      this.orbit.enabled = false
      this.pivotStart = this.pivot.matrix.clone().invert()
    })
    gizmo.addEventListener('objectChange', () => this.show(this.pivotChange()))
    gizmo.addEventListener('mouseUp', () => {
      this.orbit.enabled = true
      const change = this.pivotChange()
      if (this.view) this.act.transform(this.view.selection, change)
    })
    this.frameBox.visible = this.tower.visible = this.cursor.visible = false
    this.scene.add(this.pivot, gizmo.getHelper(), this.frameBox, this.tower, this.cursor)
  }

  update(view: View) {
    const before = this.view
    this.view = view
    const { plate, selection, tool } = view
    const recolor =
      before?.tool !== tool ||
      before.plate.materials !== plate.materials ||
      before.overhang !== view.overhang ||
      before.selection !== selection
    const present = new Set(plate.objects.map(({ id }) => id))
    for (const [id, { group }] of this.groups) {
      if (!present.has(id)) this.drop(id, group)
    }
    for (const object of plate.objects) {
      const shown = this.groups.get(object.id)
      if (shown?.source === object) {
        shown.group.matrix.copy(toMatrix4(object.matrix))
        shown.group.matrixWorldNeedsUpdate = true
        if (recolor) this.color(object, shown.group)
        continue
      }
      if (shown) this.drop(object.id, shown.group)
      this.add(object)
    }
    this.attach()
    this.showTower()
    if (!isPaint(tool)) this.hideCursor()
    this.invalidate()
  }

  override dispose() {
    for (const [id, { group }] of this.groups) this.drop(id, group)
    this.gizmo.dispose()
    super.dispose()
  }

  protected themed() {
    if (this.view) this.update({ ...this.view, selection: { ...this.view.selection } })
  }

  // ----- drawing ------------------------------------------------------------

  private add(object: PlateObject) {
    const group = new Group()
    group.matrixAutoUpdate = false
    group.matrix.copy(toMatrix4(object.matrix))
    for (const part of object.parts) {
      const mesh = meshOf(this.view!.meshes, part)
      if (!mesh) continue
      const { position, tree } = shapeOf(mesh)
      const geometry = new BufferGeometry().setAttribute('position', position)
      geometry.boundsTree = tree
      geometry.boundingSphere = tree.getBoundingBox(new Box3()).getBoundingSphere(new Sphere())
      const shown = new Mesh3D(geometry, new MeshLambertMaterial({ flatShading: true, side: DoubleSide }))
      shown.userData = { object: object.id, part: part.id }
      shown.matrixAutoUpdate = false
      shown.matrix.copy(toMatrix4(part.matrix))
      group.add(shown)
    }
    this.scene.add(group)
    group.updateMatrixWorld(true)
    this.groups.set(object.id, { source: object, group })
    this.color(object, group)
  }

  private drop(id: string, group: Group) {
    for (const child of group.children as PartMesh[]) {
      child.geometry.dispose()
      child.material.dispose()
    }
    group.removeFromParent()
    this.groups.delete(id)
  }

  private filament(index: number): Color {
    const color = this.view!.plate.materials[index]?.color
    return color ? new Color(color) : this.palette.soft
  }

  private color(object: PlateObject, group: Group) {
    const { meshes, tool, selection } = this.view!
    const outside = !isOnPlate(object, meshes)
    const isSelected = selection.objects.includes(object.id)
    for (const child of group.children as PartMesh[]) {
      const part = object.parts.find(({ id }) => id === child.userData.part)!
      const { material } = child
      const solid = part.kind === 'normal_part'
      material.transparent = !solid
      material.opacity = solid ? 1 : 0.45
      material.depthWrite = solid
      const lit = isSelected && (selection.part === null || selection.part === part.id)
      material.emissive.copy(outside ? this.palette.fault : this.palette.live)
      material.emissiveIntensity = outside ? 0.45 : lit && !isPaint(tool) ? 0.16 : 0
      this.colorFacets(child, object, part, isPaint(tool) ? tool : 'color')
    }
  }

  /** What a triangle painted with `value` looks like, or null as the part itself. */
  private facetColor(layer: Layer, value: number): Color | null {
    if (value === 0) return null
    if (layer === 'color') return this.filament(value - 1)
    return value === 1 ? this.palette.live : this.palette.fault
  }

  private colorFacets(child: PartMesh, object: PlateObject, part: Part, layer: Layer, values?: Uint8Array) {
    const { material, geometry } = child
    if (part.kind !== 'normal_part') {
      const { ink, heat, live, fault } = this.palette
      const kinds = { negative_part: ink, modifier_part: heat, support_enforcer: live, support_blocker: fault }
      material.color.copy(kinds[part.kind])
      return
    }
    const own = this.filament(part.material ?? object.material)
    const { meshes, tool, overhang } = this.view!
    const mesh = meshOf(meshes, part)!
    const painted = values ?? paintOf(part, meshes, layer)
    const steep = tool === 'supports' && layer === 'supports' ? overhangs(object, part, mesh, overhang) : null
    const hadColors = material.vertexColors
    material.vertexColors = !!painted || !!steep
    if (hadColors !== material.vertexColors) material.needsUpdate = true
    if (!painted && !steep) {
      material.color.copy(own)
      return
    }
    material.color.set(0xffffff)
    const count = mesh.triangles.length / 3
    let colors = geometry.getAttribute('color') as BufferAttribute | undefined
    if (!colors) {
      colors = new BufferAttribute(new Uint8Array(count * 9), 3, true)
      geometry.setAttribute('color', colors)
    }
    const bytes = (color: Color) => color.toArray().map((n) => Math.round(Math.min(n, 1) * 255))
    const unpainted = bytes(own)
    const warning = bytes(own.clone().lerp(this.palette.heat, 0.65))
    const known = new Map<number, number[]>()
    const array = colors.array as Uint8Array
    for (let t = 0; t < count; t++) {
      const value = painted?.[t] ?? 0
      let color = value ? known.get(value) : steep?.(t) ? warning : unpainted
      if (!color) {
        color = bytes(this.facetColor(layer, value)!)
        known.set(value, color)
      }
      for (let i = t * 9; i < t * 9 + 9; i += 3) {
        array[i] = color[0]!
        array[i + 1] = color[1]!
        array[i + 2] = color[2]!
      }
    }
    colors.needsUpdate = true
  }

  private selected(): PlateObject[] {
    const { plate, selection } = this.view!
    return plate.objects.filter(({ id }) => selection.objects.includes(id))
  }

  private selectedBox(): Box3 {
    const { selection, meshes } = this.view!
    const box = new Box3()
    for (const object of this.selected()) {
      const part = object.parts.find(({ id }) => id === selection.part)
      box.union(part ? partBox(object, part, meshes) : objectBox(object, meshes))
    }
    return box
  }

  /** Puts the frame and the handles on what is selected. */
  private attach() {
    const { tool, selection } = this.view!
    const box = this.selectedBox()
    this.frameBox.visible = !box.isEmpty() && !isPaint(tool)
    this.frameBox.box = box
    ;(this.frameBox.material as LineBasicMaterial).color = this.palette.live
    const [only, second] = this.selected()
    const mode = tool === 'rotate' || tool === 'scale' ? tool : tool === 'move' && selection.part ? 'translate' : null
    // Scaling several turned objects along one axis would skew them.
    if (box.isEmpty() || !mode || (mode === 'scale' && second)) {
      this.gizmo.detach()
      return
    }
    box.getCenter(this.pivot.position)
    this.pivot.scale.set(1, 1, 1)
    this.pivot.quaternion.identity()
    const part = only!.parts.find(({ id }) => id === selection.part)
    if (mode === 'scale') this.pivot.quaternion.copy(turnOf(only!, part))
    this.pivot.updateMatrix()
    this.gizmo.setMode(mode)
    this.gizmo.setSpace(mode === 'scale' ? 'local' : 'world')
    this.gizmo.attach(this.pivot)
  }

  private pivotChange(): Matrix4 {
    this.pivot.updateMatrix()
    return this.pivot.matrix.clone().multiply(this.pivotStart)
  }

  /** Shows the selection as `change` would leave it. */
  private show(change: Matrix4) {
    const { selection } = this.view!
    for (const { source, group } of [...this.groups.values()].filter(({ source }) => selection.objects.includes(source.id))) {
      if (selection.part === null) {
        group.matrix.copy(toMatrix4(source.matrix)).premultiply(change)
      } else {
        const child = (group.children as PartMesh[]).find(({ userData }) => userData.part === selection.part)
        const part = source.parts.find(({ id }) => id === selection.part)
        if (!child || !part) continue
        const own = toMatrix4(source.matrix)
        child.matrix.copy(own.clone().invert().multiply(change).multiply(own).multiply(toMatrix4(part.matrix)))
      }
      group.updateMatrixWorld(true)
    }
    this.frameBox.visible = false
    this.invalidate()
  }

  private showTower() {
    const { towerWidth, plate, meshes } = this.view!
    this.tower.visible = towerWidth !== null
    if (towerWidth === null) return
    const height = Math.max(5, ...plate.objects.map((object) => objectBox(object, meshes).max.z).filter(Number.isFinite))
    this.tower.scale.set(towerWidth, TOWER_DEPTH, height)
    this.tower.position.set(plate.tower[0] + towerWidth / 2, plate.tower[1] + TOWER_DEPTH / 2, height / 2)
    this.tower.material.color = this.palette.soft
  }

  // ----- pointer ------------------------------------------------------------

  private hit(event: PointerEvent) {
    this.aim(this.raycaster, event)
    const { tool } = this.view!
    const candidates = [...this.groups.values()].flatMap(({ group }) => group.children as PartMesh[])
    const [first] = this.raycaster.intersectObjects(
      // A modifier must not get in the way of the brush.
      isPaint(tool) || tool === 'flat' ? candidates.filter(({ material }) => !material.transparent) : candidates,
      false,
    )
    return first as ((typeof first & { object: PartMesh }) | undefined)
  }

  private onPlane(event: PointerEvent, plane: Plane): Vector3 | null {
    this.aim(this.raycaster, event)
    return this.raycaster.ray.intersectPlane(plane, new Vector3())
  }

  private down(event: PointerEvent) {
    if (!this.view || event.button !== 0 || !event.isPrimary || this.gizmo.dragging) return
    const { tool, selection, plate, meshes, brush } = this.view
    const hit = this.hit(event)
    const flat = (at: Vector3) => new Plane(new Vector3(0, 0, 1), -at.z)
    if (!hit) {
      const [tower] = this.tower.visible && tool === 'move' ? this.raycaster.intersectObject(this.tower) : []
      if (tower) {
        this.orbit.enabled = false
        this.gesture = { kind: 'tower', start: tower.point, plane: flat(tower.point) }
      } else {
        this.gesture = { kind: 'press', x: event.clientX, y: event.clientY }
      }
      return
    }
    const { object, part } = hit.object.userData
    const triangle = hit.faceIndex ?? 0
    if (isPaint(tool)) {
      this.orbit.enabled = false
      const owner = plate.objects.find(({ id }) => id === object)!
      const source = owner.parts.find(({ id }) => id === part)!
      const mesh = meshOf(meshes, source)!
      const values = paintOf(source, meshes, tool)?.slice() ?? new Uint8Array(mesh.triangles.length / 3)
      const value = event.shiftKey ? 0 : brush.value
      this.gesture = { kind: 'paint', target: hit.object, mesh, layer: tool, values, value }
      this.stroke(this.gesture, hit.point, triangle)
      return
    }
    if (tool === 'flat') {
      const mesh = hit.object
      const normal = new Vector3().fromArray(normalsFor(this.meshBehind(object, part)), triangle * 3)
      const turn = mesh.matrixWorld.clone().invert().transpose()
      if (mesh.matrixWorld.determinant() < 0) normal.negate()
      this.act.layFlat(object, normal.transformDirection(turn))
      return
    }
    this.orbit.enabled = false
    const isSelected = selection.objects.includes(object)
    // A second click goes from the object to its part.
    const onlyThis = isSelected && selection.objects.length === 1
    const clicked: Selection =
      event.shiftKey || event.metaKey || event.ctrlKey
        ? {
            objects: isSelected ? selection.objects.filter((id) => id !== object) : [...selection.objects, object],
            part: null,
          }
        : { objects: [object], part: onlyThis && selection.part !== null ? part : null }
    const ids = isSelected ? selection.objects : [object]
    if (!isSelected && !(event.shiftKey || event.metaKey || event.ctrlKey)) this.act.select(clicked)
    this.gesture = { kind: 'move', start: hit.point.clone(), plane: flat(hit.point), ids, clicked, change: null }
  }

  private meshBehind(object: string, part: string): Mesh {
    const { plate, meshes } = this.view!
    return meshOf(meshes, plate.objects.find(({ id }) => id === object)!.parts.find(({ id }) => id === part)!)!
  }

  private moved(event: PointerEvent) {
    if (!this.view) return
    const { gesture } = this
    if (gesture?.kind === 'paint') {
      for (const step of event.getCoalescedEvents?.() ?? [event]) {
        const hit = this.hit(step)
        if (hit?.object === gesture.target) this.stroke(gesture, hit.point, hit.faceIndex ?? 0)
      }
    }
    if (isPaint(this.view.tool)) this.showCursor(event)
    if (gesture?.kind === 'move') {
      // Only the move tool drags. With the others a drag on an object does nothing.
      const at = this.view.tool === 'move' && this.view.selection.part === null ? this.onPlane(event, gesture.plane) : null
      if (!at || (!gesture.change && at.distanceTo(gesture.start) < 1)) return
      gesture.change = new Matrix4().makeTranslation(at.x - gesture.start.x, at.y - gesture.start.y, 0)
      for (const id of gesture.ids) {
        const shown = this.groups.get(id)
        if (!shown) continue
        shown.group.matrix.copy(toMatrix4(shown.source.matrix)).premultiply(gesture.change)
        shown.group.updateMatrixWorld(true)
      }
      this.frameBox.visible = false
      this.invalidate()
    }
    if (gesture?.kind === 'tower') {
      const at = this.onPlane(event, gesture.plane)
      if (!at) return
      this.showTower()
      this.tower.position.add(at.sub(gesture.start).setZ(0))
      this.invalidate()
    }
  }

  private up(event: PointerEvent) {
    const { gesture, view } = this
    this.gesture = null
    if (!gesture || !view) return
    this.orbit.enabled = true
    switch (gesture.kind) {
      case 'move':
        if (gesture.change) this.act.transform({ objects: gesture.ids, part: null }, gesture.change)
        else this.act.select(gesture.clicked)
        break
      case 'tower':
        if (view.towerWidth !== null) {
          const { x, y } = this.tower.position
          this.act.moveTower([x - view.towerWidth / 2, y - TOWER_DEPTH / 2])
        }
        break
      case 'paint': {
        const { object, part } = gesture.target.userData
        this.act.paint(object, part, gesture.layer, gesture.values)
        break
      }
      case 'press':
        if (Math.hypot(event.clientX - gesture.x, event.clientY - gesture.y) < 4 && !isPaint(view.tool)) {
          this.act.select({ objects: [], part: null })
        }
    }
  }

  private cancel() {
    this.gesture = null
    this.orbit.enabled = true
    if (this.view) this.update({ ...this.view, selection: { ...this.view.selection } })
  }

  // ----- brush --------------------------------------------------------------

  private stroke(gesture: Gesture & { kind: 'paint' }, at: Vector3, triangle: number) {
    const { brush, plate } = this.view!
    const { target, mesh, values, value, layer } = gesture
    const facets = brush.shape === 'sphere' ? touched(target, mesh, at, triangle, brush.radius) : null
    for (const facet of facets ?? (brush.shape === 'area' ? smoothArea(mesh, triangle, brush.angle) : [triangle])) {
      values[facet] = value
    }
    const object = plate.objects.find(({ id }) => id === target.userData.object)
    const part = object?.parts.find(({ id }) => id === target.userData.part)
    if (object && part) this.colorFacets(target, object, part, layer, values)
    this.invalidate()
  }

  private showCursor(event: PointerEvent) {
    const { brush, tool } = this.view!
    const hit = brush.shape === 'sphere' && event.pointerType !== 'touch' ? this.hit(event) : undefined
    this.cursor.visible = !!hit
    if (hit) {
      this.cursor.position.copy(hit.point)
      this.cursor.scale.setScalar(brush.radius)
      this.cursor.material.color.copy(
        (!event.shiftKey && isPaint(tool) && this.facetColor(tool, brush.value)) || this.palette.sheet,
      )
    }
    this.invalidate()
  }

  private hideCursor() {
    this.cursor.visible = false
    this.invalidate()
  }
}

/** The triangles a ball around `at` touches, on the side of `triangle`. */
export function touched(target: Mesh3D, mesh: Mesh, at: Vector3, triangle: number, radius: number): number[] {
  const { tree } = shapeOf(mesh)
  const normal = normalsFor(mesh)
  const [nx, ny, nz] = [normal[triangle * 3]!, normal[triangle * 3 + 1]!, normal[triangle * 3 + 2]!]
  // In the mesh's own coordinates, where its scale changes the ball.
  const scale = Math.cbrt(Math.abs(target.matrixWorld.determinant()))
  const ball = new Sphere(at.clone().applyMatrix4(target.matrixWorld.clone().invert()), radius / scale)
  const found = [triangle]
  tree.shapecast({
    intersectsBounds: (box) => ball.intersectsBox(box),
    intersectsTriangle: (shape, index) => {
      const facing = nx * normal[index * 3]! + ny * normal[index * 3 + 1]! + nz * normal[index * 3 + 2]!
      if (facing > 0 && shape.intersectsSphere(ball)) found.push(index)
      return false
    },
  })
  return found
}
