/** What the printer's plate shows, the part or the camera, and the controls that belong to it. */
import { ArrowPathIcon, LightBulbIcon, VideoCameraIcon, VideoCameraSlashIcon } from '@heroicons/react/16/solid'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { type ReactNode, useEffect, useState } from 'react'
import { ApiError, api, request } from '../api/client'
import { useAction } from '../api/hooks'
import { keys } from '../api/live'
import type { PrinterState } from '../api/types'
import { t } from '../text'
import { Button, Segmented, Status } from './ui'

const pictureClass =
  // Fill the stage while that hides nothing that matters: the nozzle is at the top, the plate left of the middle.
  'pointer-events-none absolute inset-0 size-full object-contain [@container_(min-aspect-ratio:4/3)]:object-cover [@container_(min-aspect-ratio:4/3)]:object-[35%_0%]'

/** Chromium keeps reading a stream whose image left the page. A few of those use up its connections to the bridge. */
const endStream = (image: HTMLImageElement) => () => image.removeAttribute('src')

/** The tokens live 5 minutes and are checked only when a stream opens. */
function Stream({ shown, onFrame }: { shown: boolean; onFrame: (seen: boolean) => void }) {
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
      ref={endStream}
      src={src}
      alt={t.camera.alt}
      onLoad={() => onFrame(true)}
      onError={() => {
        onFrame(false)
        setSrc(undefined)
        setAttempt((n) => n + 1)
      }}
      className={`${pictureClass} ${shown ? '' : 'invisible'}`}
    />
  )
}

/** Browsers on Android do not show a stream of pictures, so they ask for one after the other. */
const hasStreams = !/Android/i.test(navigator.userAgent)
const SNAPSHOT_MS = 1_000

function Snapshots({ onFrame }: { onFrame: (seen: boolean) => void }) {
  const [src, setSrc] = useState<string>()
  useEffect(() => {
    let current = true
    let timer: ReturnType<typeof setTimeout>
    let made: string | undefined
    const next = async () => {
      try {
        const frame = await request('GET', '/camera/snapshot').then((response) => response.blob())
        if (!current) return
        const old = made
        made = URL.createObjectURL(frame)
        setSrc(made)
        onFrame(true)
        if (old) URL.revokeObjectURL(old)
      } catch {
        if (current) onFrame(false)
      }
      if (current) timer = setTimeout(next, SNAPSHOT_MS)
    }
    void next()
    return () => {
      current = false
      clearTimeout(timer)
      if (made) URL.revokeObjectURL(made)
    }
  }, [onFrame])
  return src && <img src={src} alt={t.camera.alt} className={pictureClass} />
}

function CameraMessage({ title, text, children }: { title: string; text?: string | null; children?: ReactNode }) {
  return (
    <div role="status" className="flex max-w-sm flex-col items-center gap-4 px-6 pb-16 text-center">
      <div className="flex flex-col gap-1">
        <p className="type-title text-balance">{title}</p>
        {text && <p className="text-base/6 text-pretty text-soft sm:text-sm/5">{text}</p>}
      </div>
      {children}
    </div>
  )
}

type View = keyof typeof t.camera.views

/** `children` is the part on its plate. The camera takes its place while it runs, unless the person chose. */
export function PrinterStage({ state, children }: { state: PrinterState; children: ReactNode }) {
  const client = useQueryClient()
  const light = useAction()
  const capture = useAction()
  const { data: camera } = useQuery({ queryKey: keys.camera, queryFn: api.camera, refetchInterval: 5_000 })
  const [chosen, setChosen] = useState<View>()
  const [seen, setSeen] = useState(false)

  const online = state.link.status === 'online'
  const on = camera?.pipeline === 'running' || camera?.capture === 'confirmed' || camera?.capture === 'requested'
  const failed = camera?.pipeline === 'failed' || camera?.pipeline === 'backoff'
  // The status is up to 5 s old, so a picture that arrived counts too.
  const live = !failed && (camera?.pipeline === 'running' || seen)
  const view = chosen ?? (on ? 'camera' : 'part')
  const lit = state.light.requested?.on ?? state.light.on ?? false

  const change = (call: () => Promise<unknown>) => {
    setSeen(false)
    capture.run(() => call().finally(() => client.invalidateQueries({ queryKey: keys.camera })))
  }
  const start = () =>
    change(() =>
      api.setCapture(true).catch((error: unknown) => {
        // A late answer says nothing: the page shows whether a picture comes.
        if (!(error instanceof ApiError && error.problem.code === 'printer_timeout')) throw error
      }),
    )
  const restart = (
    <Button icon={ArrowPathIcon} disabled={capture.busy} onClick={() => change(api.resetCamera)}>
      {t.camera.restart}
    </Button>
  )

  return (
    <>
      {view === 'part' ? (
        children
      ) : (
        <div className="dark absolute inset-0 flex items-center justify-center bg-stage text-ink [container-type:size]">
          {!online ? (
            <CameraMessage title={t.camera.offline} />
          ) : on ? (
            <>
              {/* Under the picture, until it covers it. */}
              {!seen && !failed && <CameraMessage title={`${t.camera.waiting}…`}>{!live && restart}</CameraMessage>}
              {/* The bridge reads the camera only while somebody watches, so watching starts it. */}
              {hasStreams ? <Stream shown={live} onFrame={setSeen} /> : <Snapshots onFrame={setSeen} />}
              {seen && live && (
                <div className="absolute top-3 left-3 rounded-md bg-ground px-2.5 py-1 text-base/6 sm:text-sm/5">
                  <Status tone="success">{t.camera.live}</Status>
                </div>
              )}
              {failed && (
                <CameraMessage title={t.camera.failed} text={t.camera.failedText}>
                  {restart}
                </CameraMessage>
              )}
            </>
          ) : capture.busy ? (
            <CameraMessage title={`${t.camera.waiting}…`} />
          ) : (
            <CameraMessage title={t.camera.off}>
              <Button look="primary" size="md" icon={VideoCameraIcon} onClick={start}>
                {t.camera.start}
              </Button>
            </CameraMessage>
          )}
        </div>
      )}
      <div
        className={`absolute bottom-3 left-3 z-1 flex max-w-full flex-wrap items-center gap-2 pr-6 ${view === 'camera' ? 'dark' : ''}`}
      >
        <div className="rounded-md bg-sheet">
          <Segmented
            label={t.camera.view}
            options={t.camera.views}
            value={view}
            onChange={(next) => {
              setChosen(next)
              if (next === 'camera' && online && !on) start()
            }}
          />
        </div>
        <Button
          look={lit ? 'on' : 'soft'}
          icon={LightBulbIcon}
          disabled={!online || light.busy}
          aria-pressed={lit}
          title={state.light.requested ? t.camera.lightPending : undefined}
          onClick={() => light.run(() => api.setLight({ on: !lit }))}
        >
          {t.camera.light}
        </Button>
        {view === 'camera' && online && on && (
          <Button
            icon={VideoCameraSlashIcon}
            aria-label={t.camera.stop}
            title={t.camera.stop}
            disabled={capture.busy}
            onClick={() => change(() => api.setCapture(false))}
          />
        )}
      </div>
    </>
  )
}
