/** The sliced plate, line by line. */
import {
  Box3,
  Color,
  DoubleSide,
  GLSL3,
  InstancedBufferAttribute,
  InstancedBufferGeometry,
  Float32BufferAttribute,
  Mesh,
  ShaderMaterial,
  type ShaderMaterialParameters,
  Vector3,
} from 'three'
import { readHeader } from './mesh'
import { BED } from './plate'
import { Stage3D } from './stage3d'

export interface Toolpath {
  /** As the slicer names them. The first is travel. */
  features: string[]
  layers: { z: number; start: number }[]
  moves: number
  /** Four numbers for each move, as `getFileToolpath` packs them. */
  data: Uint32Array
}

export function decodeToolpath(buffer: ArrayBuffer): Toolpath {
  const { header, at } = readHeader<Omit<Toolpath, 'data'>>(buffer)
  return { ...header, data: new Uint32Array(buffer, at, header.moves * 4) }
}

/** What the lines of the part take up, around the plate's middle. */
function bounds({ data, features }: Toolpath): Box3 {
  const box = new Box3()
  // The slicer's own lines run along the edge of the plate.
  const isPart = features.map((name, index) => index > 0 && name !== 'Custom' && name !== 'Prime tower')
  const mm = (steps: number) => steps / 200 - 30 - BED / 2
  const point = new Vector3()
  for (let i = 0; i < data.length; i += 4) {
    if (!isPart[(data[i + 3]! >>> 16) & 0xff]) continue
    box.expandByPoint(point.set(mm(data[i + 1]! & 0xffff), mm(data[i + 1]! >>> 16), (data[i + 2]! & 0xffff) / 200))
  }
  return box
}

/** In mm/min, over what leaves filament behind. */
export function speedRange({ data }: Toolpath): [number, number] {
  let [min, max] = [Number.POSITIVE_INFINITY, 0]
  for (let i = 0; i < data.length; i += 4) {
    if (((data[i + 3]! >>> 16) & 0xff) === 0) continue
    const speed = data[i + 2]! >>> 16
    if (speed < min) min = speed
    if (speed > max) max = speed
  }
  return max ? [min, max] : [0, 0]
}

/** The move that a print has reached. The printer can count its layers in another way than the file. */
export function reached({ layers, moves }: Toolpath, built: number): number {
  const at = Math.max(built, 0) * layers.length
  const layer = Math.floor(at)
  const start = layers[layer]?.start ?? moves
  return start + Math.round(((layers[layer + 1]?.start ?? moves) - start) * (at - layer))
}

const colorings = ['feature', 'filament', 'speed'] as const
export type Coloring = (typeof colorings)[number]
const MAX_FEATURES = 32

export interface LayerView {
  coloring: Coloring
  /** One for each feature. */
  featureColors: string[]
  filamentColors: string[]
  hidden: ReadonlySet<number>
  /** The first and last moves in view. */
  from: number
  to: number
  /** What comes after `to` shows faintly, and becomes solid line by line as `to` moves on. */
  ghost?: boolean
}

const vertexShader = /* glsl */ `
in uvec4 move;
in float along;
uniform uint uFrom;
uniform int uColoring;
uniform vec2 uSpeed;
uniform vec3 uFeatures[${MAX_FEATURES}];
uniform vec3 uFilaments[8];
uniform float uHidden[${MAX_FEATURES}];
uniform vec3 uSlow;
uniform vec3 uFast;
out vec3 vColor;
out vec3 vNormal;

void main() {
  vec2 a = vec2(move.x & 0xffffu, move.x >> 16) / 200.0 - 30.0 - ${(BED / 2).toFixed(1)};
  vec2 b = vec2(move.y & 0xffffu, move.y >> 16) / 200.0 - 30.0 - ${(BED / 2).toFixed(1)};
  float top = float(move.z & 0xffffu) / 200.0;
  float speed = float(move.z >> 16);
  float width = float(move.w & 0xffu) / 100.0;
  float height = float((move.w >> 8) & 0xffu) / 100.0;
  uint feature = min((move.w >> 16) & 0xffu, ${MAX_FEATURES - 1}u);
  uint filament = min(move.w >> 24, 7u);
  if (uint(gl_InstanceID) < uFrom || uHidden[feature] > 0.5) {
    gl_Position = vec4(0.0, 0.0, 2.0, 1.0);
    return;
  }
  bool isTravel = feature == 0u;
  if (isTravel) { width = 0.12; height = 0.12; }
  vec2 way = normalize(b - a + vec2(1e-6, 0.0));
  vec2 side = vec2(-way.y, way.x);
  // Lines reach into each other where they meet.
  vec2 at = mix(a, b, along) + way * (along - 0.5) * width * 0.6;
  at += side * position.x * width;
  float z = top - height * 0.5 + position.y * height;
  vNormal = normalMatrix * normalize(vec3(side * position.x, position.y));
  if (isTravel || uColoring == 0) vColor = uFeatures[feature];
  else if (uColoring == 1) vColor = uFilaments[filament];
  else vColor = mix(uSlow, uFast, clamp((speed - uSpeed.x) / max(uSpeed.y - uSpeed.x, 1.0), 0.0, 1.0));
  gl_Position = projectionMatrix * modelViewMatrix * vec4(at, z, 1.0);
}`

const fragmentShader = /* glsl */ `
in vec3 vColor;
in vec3 vNormal;
uniform float uOpacity;
out vec4 color;
void main() {
  float light = 0.55 + 0.5 * max(dot(normalize(vNormal), normalize(vec3(-0.35, 0.7, 0.75))), 0.0);
  // The sheen gives black filament a shape.
  vec3 lit = vColor * light + 0.05 * light * light * light;
  color = linearToOutputTexel(vec4(mix(vec3(light), lit, step(1.0, uOpacity)), uOpacity));
}`

/** A line's four edges at both of its ends. */
function lineGeometry(moves: InstancedBufferAttribute) {
  const [edges, along, index]: [number[], number[], number[]] = [[], [], []]
  for (const end of [0, 1]) {
    for (const [x, y] of [[-0.5, 0], [0, 0.5], [0.5, 0], [0, -0.5]] as const) {
      edges.push(x, y, 0)
      along.push(end)
    }
  }
  for (let i = 0; i < 4; i++) {
    const next = (i + 1) % 4
    index.push(i, i + 4, next, next, i + 4, next + 4)
  }
  const geometry = new InstancedBufferGeometry()
  geometry.setAttribute('position', new Float32BufferAttribute(edges, 3))
  geometry.setAttribute('along', new Float32BufferAttribute(along, 1))
  geometry.setAttribute('move', moves)
  geometry.setIndex(index)
  return geometry
}

const vectors = (colors: string[], count: number) =>
  Array.from({ length: count }, (_, i) => new Vector3().setFromColor(new Color(colors[i] ?? '#888888')))

type Lines = Mesh<InstancedBufferGeometry, ShaderMaterial>

export const speedColors = ['#2f6fd6', '#ffb21a'] as const

const BUILD_MS = 1_400

/** The plate, and on it the lines of a toolpath once `show` brings them. */
export class LayerStage extends Stage3D {
  private readonly shared = {
    uColoring: { value: 0 },
    uSpeed: { value: [0, 0] },
    uFeatures: { value: vectors([], MAX_FEATURES) },
    uFilaments: { value: vectors([], 8) },
    uHidden: { value: new Float32Array(MAX_FEATURES) },
    uSlow: { value: new Color(speedColors[0]) },
    uFast: { value: new Color(speedColors[1]) },
  }
  private lines: Lines | null = null
  /** The lines to come: first how far away they are, then only the nearest ones in white. */
  private ghost: { depth: Lines; surface: Lines } | null = null
  private path: Toolpath | null = null
  /** The `to` that the solid lines are at, or on their way to. */
  private goal: number | null = null
  private building = 0

  /** With `isWhole` it shows all of the plate, whatever was in view before. */
  constructor(host: HTMLElement, isWhole = false) {
    super(host)
    if (!isWhole) return
    this.isPlaced = false
    this.home()
  }

  show(path: Toolpath) {
    this.clear()
    this.path = path
    this.shared.uSpeed.value = speedRange(path)
    const moves = new InstancedBufferAttribute(path.data, 4)
    this.lines = this.add(moves)
    this.ghost = {
      depth: this.add(moves, { transparent: true, colorWrite: false }),
      surface: this.add(moves, { transparent: true, depthWrite: false }, 0.2),
    }
    this.ghost.depth.renderOrder = 1
    this.ghost.surface.renderOrder = 2
    const box = bounds(path)
    if (box.isEmpty()) return
    box.min.z = 0
    this.subject = { middle: box.getCenter(new Vector3()), across: Math.max(60, box.getSize(new Vector3()).length() * 1.25) }
    if (!this.isPlaced || !this.sees(box)) this.home()
  }

  private add(moves: InstancedBufferAttribute, look: ShaderMaterialParameters = {}, opacity = 1): Lines {
    const material = new ShaderMaterial({
      glslVersion: GLSL3,
      vertexShader,
      fragmentShader,
      side: DoubleSide,
      uniforms: { ...this.shared, uFrom: { value: 0 }, uOpacity: { value: opacity } },
      ...look,
    })
    const lines = new Mesh(lineGeometry(moves), material)
    lines.frustumCulled = false
    this.scene.add(lines)
    return lines
  }

  private sees(box: Box3) {
    this.camera.updateMatrixWorld()
    const corner = new Vector3()
    return [0, 1, 2, 3, 4, 5, 6, 7].every((i) => {
      corner.set(box[i & 1 ? 'max' : 'min'].x, box[i & 2 ? 'max' : 'min'].y, box[i & 4 ? 'max' : 'min'].z)
      const { x, y, z } = corner.project(this.camera)
      return Math.max(Math.abs(x), Math.abs(y), Math.abs(z)) < 1
    })
  }

  update({ coloring, featureColors, filamentColors, hidden, from, to, ghost = false }: LayerView) {
    if (!this.lines || !this.ghost || !this.path) return
    this.shared.uColoring.value = colorings.indexOf(coloring)
    this.shared.uFeatures.value = vectors(featureColors, MAX_FEATURES)
    this.shared.uFilaments.value = vectors(filamentColors, 8)
    this.shared.uHidden.value = Float32Array.from({ length: MAX_FEATURES }, (_, i) => +hidden.has(i))
    this.lines.material.uniforms.uFrom!.value = from
    const wasGhost = this.ghost.surface.visible
    this.ghost.depth.visible = this.ghost.surface.visible = ghost
    if (to === this.goal) return this.invalidate()
    // Only a print that moves on grows. The first view of it is where it stands.
    const grows =
      ghost && wasGhost && this.goal !== null && to > this.goal && !matchMedia('(prefers-reduced-motion: reduce)').matches
    this.goal = to
    cancelAnimationFrame(this.building)
    if (!grows) return this.reach(to)
    const start = this.lines.geometry.instanceCount
    let begin: number | undefined
    const step = (now: number) => {
      begin ??= now
      const time = Math.min((now - begin) / BUILD_MS, 1)
      this.reach(Math.round(start + (to - start) * time))
      if (time < 1) this.building = requestAnimationFrame(step)
    }
    this.building = requestAnimationFrame(step)
  }

  private reach(to: number) {
    this.lines!.geometry.instanceCount = to
    for (const { geometry, material } of Object.values(this.ghost!)) {
      geometry.instanceCount = this.path!.moves
      material.uniforms.uFrom!.value = to
    }
    this.invalidate()
  }

  private clear() {
    cancelAnimationFrame(this.building)
    for (const lines of [this.lines, this.ghost?.depth, this.ghost?.surface]) {
      if (!lines) continue
      this.scene.remove(lines)
      lines.geometry.dispose()
      lines.material.dispose()
    }
    this.lines = this.ghost = null
    this.goal = null
  }

  override dispose() {
    this.clear()
    super.dispose()
  }

  /** An empty plate that nobody turned has no view worth keeping. */
  protected override handsOver() {
    return this.isPlaced || this.path !== null
  }

  protected themed() {}
}
