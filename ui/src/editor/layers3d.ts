/** The sliced plate, line by line. */
import {
  Box3,
  Color,
  GLSL3,
  InstancedBufferAttribute,
  InstancedBufferGeometry,
  Float32BufferAttribute,
  Mesh,
  ShaderMaterial,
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

export const colorings = ['feature', 'filament', 'speed'] as const
export type Coloring = (typeof colorings)[number]
export const MAX_FEATURES = 32

export interface LayerView {
  coloring: Coloring
  /** One for each feature. */
  featureColors: string[]
  filamentColors: string[]
  hidden: ReadonlySet<number>
  /** The first and last moves in view. */
  from: number
  to: number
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
out vec4 color;
void main() {
  float light = 0.55 + 0.5 * max(dot(normalize(vNormal), normalize(vec3(-0.35, 0.7, 0.75))), 0.0);
  color = linearToOutputTexel(vec4(vColor * light, 1.0));
}`

/** A line's four edges at both of its ends. */
function lineGeometry(path: Toolpath) {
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
  geometry.setAttribute('move', new InstancedBufferAttribute(path.data, 4))
  geometry.setIndex(index)
  return geometry
}

const vectors = (colors: string[], count: number) =>
  Array.from({ length: count }, (_, i) => new Vector3().setFromColor(new Color(colors[i] ?? '#888888')))

export const speedColors = ['#2f6fd6', '#ffb21a'] as const

export class LayerStage extends Stage3D {
  private readonly lines: Mesh<InstancedBufferGeometry, ShaderMaterial>

  constructor(host: HTMLElement, path: Toolpath) {
    super(host)
    const material = new ShaderMaterial({
      glslVersion: GLSL3,
      vertexShader,
      fragmentShader,
      side: 2,
      uniforms: {
        uFrom: { value: 0 },
        uColoring: { value: 0 },
        uSpeed: { value: speedRange(path) },
        uFeatures: { value: vectors([], MAX_FEATURES) },
        uFilaments: { value: vectors([], 8) },
        uHidden: { value: new Float32Array(MAX_FEATURES) },
        uSlow: { value: new Color(speedColors[0]) },
        uFast: { value: new Color(speedColors[1]) },
      },
    })
    this.lines = new Mesh(lineGeometry(path), material)
    this.lines.frustumCulled = false
    this.scene.add(this.lines)
    const box = bounds(path)
    if (!box.isEmpty()) {
      box.min.z = 0
      this.subject = { middle: box.getCenter(new Vector3()), across: Math.max(60, box.getSize(new Vector3()).length() * 1.25) }
      this.home()
    }
  }

  update({ coloring, featureColors, filamentColors, hidden, from, to }: LayerView) {
    const { uniforms } = this.lines.material
    uniforms.uColoring!.value = colorings.indexOf(coloring)
    uniforms.uFeatures!.value = vectors(featureColors, MAX_FEATURES)
    uniforms.uFilaments!.value = vectors(filamentColors, 8)
    uniforms.uHidden!.value = Float32Array.from({ length: MAX_FEATURES }, (_, i) => +hidden.has(i))
    uniforms.uFrom!.value = from
    this.lines.geometry.instanceCount = to
    this.invalidate()
  }

  override dispose() {
    this.lines.geometry.dispose()
    this.lines.material.dispose()
    super.dispose()
  }

  protected themed() {}
}
