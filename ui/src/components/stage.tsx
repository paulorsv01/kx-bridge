/** The printer's plate: the part or the camera, and how far the print is. */
import { ArrowPathIcon, LightBulbIcon, VideoCameraIcon, VideoCameraSlashIcon } from '@heroicons/react/16/solid'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { type ReactNode, useEffect, useId, useState } from 'react'
import { api } from '../api/client'
import { useAction } from '../api/hooks'
import { keys } from '../api/live'
import type { PrinterState } from '../api/types'
import { builtFraction, type LayerProgress } from '../domain/printer'
import { format, t } from '../text'
import { Button } from './ui'

/** The plate's grid, seen from where the part's picture is drawn (picture.rs). */
function Plate() {
  const id = useId()
  return (
    <svg className="absolute inset-0 -z-1 size-full" aria-hidden="true">
      <defs>
        <pattern
          id={id}
          width="56"
          height="56"
          patternUnits="userSpaceOnUse"
          patternTransform="matrix(0.825 0.246 0.565 -0.359 0 0)"
        >
          <path d="M0 0H56M0 0V56" className="fill-none stroke-ink/20" strokeWidth="2" />
        </pattern>
      </defs>
      <rect width="100%" height="100%" fill={`url(#${id})`} />
    </svg>
  )
}

export function Stage({ children, ruler, controls }: { children?: ReactNode; ruler?: ReactNode; controls?: ReactNode }) {
  return (
    <div className="relative isolate flex h-80 min-w-0 overflow-hidden rounded-lg bg-plate sm:h-[clamp(20rem,100dvh-17rem,42rem)]">
      <Plate />
      <div className="flex min-w-0 flex-1 items-center justify-center p-6 pb-20 sm:p-10 sm:pb-16">{children}</div>
      {ruler}
      {controls && <div className="absolute bottom-3 left-3 z-1 flex flex-wrap gap-2">{controls}</div>}
    </div>
  )
}

/** The height of the print, in layers. It grows the way the part does. */
export function Ruler({ progress }: { progress: LayerProgress }) {
  const { fraction, layer, total_layers } = progress
  const built = builtFraction(progress)
  // Near an end the label stays inside the scale.
  const label = Math.min(Math.max(built, 0.06), 0.86)
  return (
    <div
      role="progressbar"
      aria-label={t.panel.progress}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.floor(fraction * 100)}
      className="relative my-6 mr-5 w-24 shrink-0 text-right sm:my-8 sm:mr-8 sm:w-28"
      style={{ '--at': `${built * 100}%`, '--label': `${label * 100}%` } as React.CSSProperties}
    >
      <div className="absolute inset-y-0 right-0 w-3 bg-ink/15 bg-[repeating-linear-gradient(to_top,transparent_0_calc(10%-1px),var(--plate)_calc(10%-1px)_10%)]" />
      <div className="absolute right-0 bottom-0 h-(--at) w-3 bg-ink" />
      {total_layers !== null && (
        <p className="absolute top-0 right-5 text-sm/none text-ink/75 tabular-nums">{t.panel.layers(format.number(total_layers))}</p>
      )}
      <div className="absolute right-5 bottom-(--label) translate-y-1/2 tabular-nums">
        <p className="type-title">{format.percent(fraction)}</p>
        {layer !== null && <p className="text-sm/none text-ink/75">{t.panel.layer(format.number(layer))}</p>}
      </div>
    </div>
  )
}

/** The tokens live 5 minutes and are checked only when a stream opens. */
function Stream({ shown }: { shown: boolean }) {
  const [src, setSrc] = useState<string>()
  const [attempt, setAttempt] = useState(0)
  useEffect(() => {
    let current = true
    const retry = setTimeout(
      () =>
        api
          .cameraToken()
          .then(({ token }) => current && setSrc(`/api/v2/camera/stream?token=${encodeURIComponent(token)}`))
          .catch(() => current && setAttempt((n) => n + 1)),
      attempt === 0 ? 0 : 3_000,
    )
    return () => {
      current = false
      clearTimeout(retry)
    }
  }, [attempt])
  return (
    <img
      src={src}
      alt={t.camera.alt}
      onError={() => {
        setSrc(undefined)
        setAttempt((n) => n + 1)
      }}
      className={`absolute inset-0 -z-1 size-full bg-[#10171a] object-contain ${shown ? '' : 'invisible'}`}
    />
  )
}

/** The plate of the printer itself. The camera takes the part's place while it runs. */
export function LiveStage({ state, children, ruler }: { state: PrinterState; children?: ReactNode; ruler?: ReactNode }) {
  const client = useQueryClient()
  const { run, busy } = useAction()
  const { data: camera } = useQuery({ queryKey: keys.camera, queryFn: api.camera, refetchInterval: 5_000 })
  const online = state.link.status === 'online'
  const live = camera?.pipeline === 'running'
  const on = live || camera?.capture === 'confirmed' || camera?.capture === 'requested'
  const { light } = state
  const lit = light.requested?.on ?? light.on ?? false
  const change = (call: () => Promise<unknown>) =>
    run(() => call().finally(() => client.invalidateQueries({ queryKey: keys.camera })))
  return (
    <Stage
      // The picture would hide the scale.
      ruler={on ? undefined : ruler}
      controls={
        <>
          <Button
            icon={on ? VideoCameraSlashIcon : VideoCameraIcon}
            disabled={!online || busy}
            onClick={() => change(() => api.setCapture(!on))}
          >
            {on ? t.camera.stop : t.camera.start}
          </Button>
          {on && (
            <Button
              icon={ArrowPathIcon}
              aria-label={t.camera.restart}
              title={t.camera.restart}
              disabled={busy}
              onClick={() => change(api.resetCamera)}
            />
          )}
          <Button
            look={lit ? 'primary' : 'soft'}
            icon={LightBulbIcon}
            disabled={!online || busy}
            aria-pressed={lit}
            title={light.requested ? t.camera.lightPending : undefined}
            onClick={() => run(() => api.setLight({ on: !lit }))}
          >
            {t.camera.light}
          </Button>
        </>
      }
    >
      {/* The bridge reads the camera only while somebody watches, so watching starts it. */}
      {on ? <Stream shown={live} /> : children}
      {on && !live && <p role="status">{t.camera.waiting}…</p>}
    </Stage>
  )
}

/** A plate with what belongs to it at its side. */
export function Bench({ stage, children }: { stage: ReactNode; children: ReactNode }) {
  return (
    <div className="grid grid-cols-1 gap-6 md:grid-cols-[minmax(0,1fr)_20rem] lg:gap-10 xl:grid-cols-[minmax(0,1fr)_23rem]">
      {stage}
      <div className="flex min-w-0 flex-col gap-7">{children}</div>
    </div>
  )
}
