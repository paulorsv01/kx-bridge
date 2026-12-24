/** The part on the plate, line by line, as it stands on the printer. */
import { ViewfinderCircleIcon } from '@heroicons/react/16/solid'
import { useQuery } from '@tanstack/react-query'
import { type ReactNode, type Ref, type RefObject, useEffect, useImperativeHandle, useRef, useState } from 'react'
import { api } from '../api/client'
import { useImage } from '../api/hooks'
import { builtFraction, type LayerProgress } from '../domain/printer'
import { lastPicture } from '../editor/stage3d'
import { decodeToolpath, type LayerView, LayerStage, reached, type Toolpath } from '../editor/layers3d'
import { t } from '../text'
import { Button, Progress } from './ui'

export const useToolpath = (fileId: string | null) =>
  useQuery({
    queryKey: ['toolpath', fileId],
    queryFn: () => api.toolpath(fileId!).then(decodeToolpath),
    enabled: fileId !== null,
    staleTime: Number.POSITIVE_INFINITY,
    gcTime: 60_000,
    retry: false,
  })

/** `home` brings all of the part into view. */
export type PlateHandle = { home: () => void }

/** The plate in 3D, with the lines of `path` once there is one. */
export function Plate({
  path,
  view,
  isWhole,
  onFail,
  ref,
}: {
  path?: Toolpath
  view?: LayerView
  /** Shows all of the plate at first, and not what was in view before. */
  isWhole?: boolean
  /** The browser has no WebGL. */
  onFail?: () => void
  ref?: Ref<PlateHandle>
}) {
  const host = useRef<HTMLDivElement>(null)
  const stage = useRef<LayerStage>(null)
  useImperativeHandle(ref, () => ({ home: () => stage.current?.home() }), [])
  useEffect(() => {
    try {
      stage.current = new LayerStage(host.current!, isWhole)
    } catch {
      onFail?.()
    }
    return () => {
      stage.current?.dispose()
      stage.current = null
    }
    // One stage for as long as the plate is on the page.
  }, [])
  useEffect(() => {
    if (path) stage.current?.show(path)
  }, [path])
  useEffect(() => {
    if (view) stage.current?.update(view)
  })
  return (
    <div
      ref={host}
      {...(path ? { role: 'img', 'aria-label': t.job.preview } : { 'aria-hidden': true })}
      className="absolute inset-0"
    />
  )
}

/** Nothing on the plate. Without WebGL there is no plate either. */
export const EmptyPlate = () => <Plate isWhole />

/** The travel moves leave nothing behind. */
const TRAVEL: ReadonlySet<number> = new Set([0])

export function PrintedPart({
  fileId,
  filaments,
  progress,
  fallback,
  children,
}: {
  /** The G-code. */
  fileId: string
  /** The colour of each filament, by its number in the G-code. */
  filaments: string[]
  /** How far the print is, or null when all of it is printed. */
  progress: LayerProgress | null
  /** Shows when there is no toolpath, or no WebGL to draw it. */
  fallback?: ReactNode
  /** More buttons over the plate. */
  children?: ReactNode
}) {
  const { data: path, isPending, isError } = useToolpath(fileId)
  const [failed, setFailed] = useState(false)
  const plate = useRef<PlateHandle>(null)
  if (failed || isError || path?.moves === 0) return fallback
  return (
    <>
      <Plate
        ref={plate}
        path={path}
        onFail={() => setFailed(true)}
        view={
          path && {
            coloring: 'filament',
            featureColors: [],
            filamentColors: filaments,
            hidden: TRAVEL,
            from: 0,
            to: progress ? reached(path, builtFraction(progress)) : path.moves,
            ghost: progress !== null,
          }
        }
      />
      {isPending && <PlateLoading />}
      <div className="absolute top-3 left-3 z-1 flex gap-2 sm:top-4 sm:left-4">
        {children}
        {path && <ShowAll plate={plate} />}
      </div>
    </>
  )
}

/** The way back for who turned the plate too far. */
export const ShowAll = ({ plate }: { plate: RefObject<PlateHandle | null> }) => (
  <Button icon={ViewfinderCircleIcon} aria-label={t.layers.home} title={t.layers.home} onClick={() => plate.current?.home()} />
)

/** Along the top edge of the plate, while its lines are on their way. */
export const PlateLoading = () => (
  <div className="absolute inset-x-0 top-0">
    <Progress value={null} label={t.layers.loading} />
  </div>
)

/** What the editor showed when it closed, in the same place, so that the part stays while its lines are made. */
export function LastPlate() {
  const [src, setSrc] = useState<string>()
  useEffect(() => setSrc(lastPicture()), [])
  return src && <img src={src} alt="" className="absolute inset-0 size-full object-cover" />
}

/** A still picture of the part, for when its lines are gone or cannot be drawn. */
export function PartPicture({ path }: { path: string }) {
  const src = useImage(path)
  return src && <img src={src} alt={t.job.preview} className="absolute inset-0 size-full bg-plate object-contain p-8" />
}
