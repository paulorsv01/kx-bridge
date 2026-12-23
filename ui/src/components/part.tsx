/** The part on the plate, as printed so far. */
import { useQuery } from '@tanstack/react-query'
import { useEffect, useRef } from 'react'
import { request } from '../api/client'
import { t } from '../text'

type Picture = { width: number; height: number; pixels: Uint8ClampedArray; heights: Uint8ClampedArray | null }

/** The data of a PNG's chunk, if it has one of this kind. */
function chunk(png: DataView<ArrayBuffer>, kind: string): ArrayBuffer | undefined {
  let at = 8
  while (at + 12 <= png.byteLength) {
    const length = png.getUint32(at)
    const name = String.fromCharCode(...new Uint8Array(png.buffer, at + 4, 4))
    if (name === kind) return png.buffer.slice(at + 8, at + 8 + length)
    at += length + 12
  }
}

async function pixels(png: ArrayBuffer) {
  const bitmap = await createImageBitmap(new Blob([png], { type: 'image/png' }))
  const { width, height } = bitmap
  const context = new OffscreenCanvas(width, height).getContext('2d')!
  context.drawImage(bitmap, 0, 0)
  bitmap.close()
  return { width, height, data: context.getImageData(0, 0, width, height).data }
}

/** Reads the picture without its empty border. */
async function read(path: string): Promise<Picture> {
  const png = await (await request('GET', path)).arrayBuffer()
  const image = await pixels(png)
  const grey = chunk(new DataView(png), 'kxHt')
  const heights = grey && (await pixels(grey)).data

  let [left, top, right, bottom] = [image.width, image.height, 0, 0]
  for (let y = 0; y < image.height; y++) {
    for (let x = 0; x < image.width; x++) {
      if (!image.data[(y * image.width + x) * 4 + 3]) continue
      left = Math.min(left, x)
      right = Math.max(right, x + 1)
      top = Math.min(top, y)
      bottom = Math.max(bottom, y + 1)
    }
  }
  const [width, height] = [Math.max(right - left, 1), Math.max(bottom - top, 1)]
  const part: Picture = {
    width,
    height,
    pixels: new Uint8ClampedArray(width * height * 4),
    heights: heights ? new Uint8ClampedArray(width * height) : null,
  }
  for (let y = 0; y < height; y++) {
    const from = ((y + top) * image.width + left) * 4
    part.pixels.set(image.data.subarray(from, from + width * 4), y * width * 4)
    if (part.heights && heights) for (let x = 0; x < width; x++) part.heights[y * width + x] = heights[from + x * 4]!
  }
  return part
}

const GHOST = 0.2

function draw(canvas: HTMLCanvasElement, { width, height, pixels, heights }: Picture, fraction: number) {
  const context = canvas.getContext('2d')
  if (!context) return
  const frame = new ImageData(new Uint8ClampedArray(pixels), width, height)
  const { data } = frame
  const reached = fraction * 255
  for (let i = 0; i < width * height; i++) {
    // A picture from another slicer has no heights: fill it from the bottom.
    const level = heights ? heights[i]! : 255 * (1 - Math.floor(i / width) / height)
    const at = i * 4
    if (level > reached) {
      const grey = data[at]! * 0.3 + data[at + 1]! * 0.59 + data[at + 2]! * 0.11
      data[at] = data[at + 1] = data[at + 2] = grey
      data[at + 3]! *= GHOST
    }
  }
  context.putImageData(frame, 0, 0)
}

const BUILD_MS = 900

/** `fraction` is how much of it is printed. With `build`, it rises from the plate when it first shows. */
export function Part({ path, fraction = 1, build = false }: { path: string; fraction?: number; build?: boolean }) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const built = useRef(false)
  const { data: picture } = useQuery({
    queryKey: ['part', path],
    queryFn: () => read(path),
    staleTime: Number.POSITIVE_INFINITY,
    retry: false,
  })
  useEffect(() => {
    if (!picture || !canvas.current) return
    const target = canvas.current
    target.width = picture.width
    target.height = picture.height
    if (!build || built.current || matchMedia('(prefers-reduced-motion: reduce)').matches) {
      draw(target, picture, fraction)
      return
    }
    let frame = 0
    let start: number | undefined
    const step = (now: number) => {
      start ??= now
      const time = Math.min((now - start) / BUILD_MS, 1)
      draw(target, picture, fraction * (1 - (1 - time) ** 3))
      if (time < 1) frame = requestAnimationFrame(step)
      else built.current = true
    }
    frame = requestAnimationFrame(step)
    return () => cancelAnimationFrame(frame)
  }, [picture, fraction, build])
  if (!picture) return null
  return (
    <canvas
      ref={canvas}
      role="img"
      aria-label={t.job.preview}
      className="size-full object-contain drop-shadow-[0_10px_14px_rgb(16_23_26/0.28)]"
    />
  )
}
