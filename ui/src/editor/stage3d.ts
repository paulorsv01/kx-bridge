/** The plate in three dimensions: what the editor and the layer view share. */
import {
  AmbientLight,
  BufferGeometry,
  Color,
  DirectionalLight,
  Float32BufferAttribute,
  LineBasicMaterial,
  LineSegments,
  Mesh,
  MeshBasicMaterial,
  PerspectiveCamera,
  PlaneGeometry,
  Raycaster,
  Scene,
  Vector2,
  Vector3,
  WebGLRenderer,
} from 'three'
import { OrbitControls } from 'three/addons/controls/OrbitControls.js'
import { BED } from './plate'

const HOME = new Vector3(0.45, -1, 0.75)

const colors = ['ground', 'sheet', 'plate', 'ink', 'soft', 'live', 'heat', 'fault', 'done'] as const
export type Palette = Record<(typeof colors)[number], Color>

function readPalette(): Palette {
  const style = getComputedStyle(document.documentElement)
  return Object.fromEntries(colors.map((name) => [name, new Color(style.getPropertyValue(`--${name}`).trim())])) as Palette
}

/** Lines `step` mm apart, without those that a coarser grid draws. */
function grid(step: number, except: number): BufferGeometry {
  const points: number[] = []
  const edge = BED / 2
  for (let at = -edge; at <= edge; at += step) {
    if (except && Math.abs(at % except) < 1e-6) continue
    points.push(at, -edge, 0, at, edge, 0, -edge, at, 0, edge, at, 0)
  }
  return new BufferGeometry().setAttribute('position', new Float32BufferAttribute(points, 3))
}

export abstract class Stage3D {
  protected readonly scene = new Scene()
  protected readonly camera = new PerspectiveCamera(32, 1, 5, 5000)
  protected readonly orbit: OrbitControls
  protected palette = readPalette()
  private readonly renderer: WebGLRenderer
  private readonly bed = new Mesh(new PlaneGeometry(BED, BED), new MeshBasicMaterial())
  private readonly fine = new LineSegments(grid(10, 50), new LineBasicMaterial({ transparent: true, opacity: 0.1 }))
  private readonly coarse = new LineSegments(grid(50, 0), new LineBasicMaterial({ transparent: true, opacity: 0.3 }))
  private readonly resizes: ResizeObserver
  private readonly themes: MutationObserver
  private frame = 0

  /** Throws when the browser has no WebGL. `before` adds listeners that go ahead of the camera's. */
  constructor(
    protected readonly host: HTMLElement,
    before: (camera: PerspectiveCamera, canvas: HTMLCanvasElement) => void = () => {},
  ) {
    this.renderer = new WebGLRenderer({ antialias: true, alpha: true })
    const canvas = this.renderer.domElement
    canvas.style.touchAction = 'none'
    canvas.style.display = 'block'
    host.append(canvas)
    this.camera.up.set(0, 0, 1)
    before(this.camera, canvas)
    this.orbit = new OrbitControls(this.camera, canvas)
    this.orbit.maxPolarAngle = Math.PI * 0.95
    this.orbit.minDistance = 20
    this.orbit.maxDistance = 1500
    this.orbit.addEventListener('change', this.invalidate)

    // A little below the plate, so that nothing standing on it flickers.
    this.bed.position.z = -0.15
    this.fine.position.z = this.coarse.position.z = -0.1
    const sun = new DirectionalLight(0xffffff, 2.2)
    sun.position.set(-0.4, 0.8, 1)
    // The light moves with the eye: every side that is seen is lit.
    this.camera.add(sun, sun.target)
    this.scene.add(this.camera, new AmbientLight(0xffffff, 1.1), this.bed, this.fine, this.coarse)
    this.paint()

    this.resizes = new ResizeObserver(() => this.resize())
    this.resizes.observe(host)
    this.themes = new MutationObserver(() => {
      this.palette = readPalette()
      this.paint()
      this.themed()
      this.invalidate()
    })
    this.themes.observe(document.documentElement, { attributeFilter: ['class'] })
    this.resize()
    this.home()
  }

  /** The colours of the page changed. */
  protected abstract themed(): void

  readonly invalidate = () => {
    this.frame ||= requestAnimationFrame(() => {
      this.frame = 0
      this.renderer.render(this.scene, this.camera)
    })
  }

  /** What `home` shows: its middle, and how far across it is. */
  protected subject = { middle: new Vector3(0, 0, 25), across: BED * Math.SQRT2 }

  /** Back to where all of it is in view. */
  home() {
    // A narrow view needs more distance.
    const distance = (this.subject.across * 1.63) / Math.min(1, this.camera.aspect * 0.85)
    this.orbit.target.copy(this.subject.middle)
    this.camera.position.copy(HOME).normalize().multiplyScalar(distance).add(this.orbit.target)
    this.orbit.update()
    this.invalidate()
  }

  dispose() {
    cancelAnimationFrame(this.frame)
    this.resizes.disconnect()
    this.themes.disconnect()
    this.orbit.dispose()
    this.renderer.dispose()
    this.renderer.forceContextLoss()
    this.renderer.domElement.remove()
  }

  /** A ray from the eye through the pointer. */
  protected aim(raycaster: Raycaster, event: { clientX: number; clientY: number }) {
    const { left, top, width, height } = this.renderer.domElement.getBoundingClientRect()
    const at = new Vector2(((event.clientX - left) / width) * 2 - 1, 1 - ((event.clientY - top) / height) * 2)
    raycaster.setFromCamera(at, this.camera)
  }

  private resize() {
    const { clientWidth: width, clientHeight: height } = this.host
    if (!width || !height) return
    this.renderer.setPixelRatio(Math.min(devicePixelRatio, 2))
    this.renderer.setSize(width, height)
    this.camera.aspect = width / height
    this.camera.updateProjectionMatrix()
    this.invalidate()
  }

  private paint() {
    this.bed.material.color = this.palette.plate
    this.fine.material.color = this.coarse.material.color = this.palette.ink
  }
}
