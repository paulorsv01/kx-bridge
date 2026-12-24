import { CubeIcon, Square3Stack3DIcon } from '@heroicons/react/24/outline'
import type { FileKind } from '../api/types'
import { useImage } from '../api/hooks'

/** The part on the plate, filling its box. Without a picture, an outline: layers for a G-code, a solid for a model. */
export function Picture({ path, kind }: { path: string | null; kind: FileKind }) {
  const src = useImage(path)
  const Outline = kind === 'gcode' ? Square3Stack3DIcon : CubeIcon
  return (
    <span className="flex size-full items-center justify-center bg-plate">
      {src ? (
        <img src={src} alt="" className="size-full object-contain p-[4%]" />
      ) : (
        <Outline className="size-1/3 stroke-white/55" strokeWidth="1" aria-hidden="true" />
      )}
    </span>
  )
}
